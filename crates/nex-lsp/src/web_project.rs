//! The files of the opened folder, for the web workers. A worker cannot
//! read them itself, so it asks (web/src/project.mjs):
//!
//! - `nex/files` with the folder's `uri` gets `{files: [{uri, stamp}]}`,
//!   without what searches leave out (`fs::SKIPPED`). The stamp changes
//!   with the file; it is `null` for a file that was never read.
//! - `nex/list` with `uris` of folders gets `{folders: [{name: whether it
//!   is a folder} or null]}`, also for those that `nex/files` leaves out.
//! - `nex/read` with `uris` gets `{files: [{text, stamp} or null]}`.
//! - `fs/readFile` with a path, from yaml-language-server, gets the text.
//!
//! and it is told `nex/changed` when files changed, came or went.

use crate::uri::{path_in_uri, path_to_uri};
use nex_core::fs;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use web_time::Instant;

/// The most files a server gets, and folder entries looked at for them.
const MAX_FILES: usize = 10_000;
const MAX_ENTRIES: usize = 60_000;
/// Larger files (generated ones) are left out.
const MAX_FILE: usize = 2 << 20;
/// How long to wait for folders to be listed.
const PATIENCE: Duration = Duration::from_secs(20);
/// In the place of what a connection may not read: nothing has this name.
const NOWHERE: &str = "\0";

enum Question {
    Files {
        root: PathBuf,
    },
    List {
        paths: Vec<PathBuf>,
    },
    Read {
        paths: Vec<PathBuf>,
        texts: Vec<Option<Value>>,
    },
    Text(PathBuf),
}

struct Asked {
    conn: u64,
    id: Value,
    since: Instant,
    question: Question,
}

#[derive(Default)]
struct State {
    asked: Vec<Asked>,
    /// The connections that asked: they hear of changes.
    listening: Vec<u64>,
    /// The mirror's count of changes the servers know of.
    told: u64,
    focused: bool,
    /// The connections of extensions, and the folder each may read.
    fenced: Vec<(u64, Option<PathBuf>)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Connection `conn` is of an extension: it gets only what is in `root`.
pub fn fence(conn: u64, root: Option<&Path>) {
    let root = root.map(Path::to_path_buf);
    STATE.with(|s| s.borrow_mut().fenced.push((conn, root)));
}

/// Takes `message` of connection `conn` if it asks for files.
pub fn take(conn: u64, message: &Value) -> bool {
    let params = &message["params"];
    let fence = STATE.with(|s| {
        let s = s.borrow();
        let found = s.fenced.iter().find(|(c, _)| *c == conn);
        found.map(|(_, root)| root.clone())
    });
    let inside = |p: &PathBuf| match &fence {
        None => true,
        Some(None) => false,
        Some(Some(root)) => {
            p.starts_with(root) && !p.components().any(|c| c == Component::ParentDir)
        }
    };
    let path = |v: &Value| {
        let p = v.as_str().and_then(path_in_uri).unwrap_or_default();
        Some(p).filter(&inside).unwrap_or_else(|| NOWHERE.into())
    };
    let paths = || -> Vec<PathBuf> {
        let list = params["uris"].as_array().into_iter().flatten();
        list.map(path).collect()
    };
    let question = match message["method"].as_str() {
        Some("nex/files") => Question::Files {
            root: path(&params["uri"]),
        },
        Some("nex/list") => Question::List { paths: paths() },
        Some("nex/read") => {
            let paths = paths();
            Question::Read {
                texts: vec![None; paths.len()],
                paths,
            }
        }
        // (a list of one in some versions of the protocol's library)
        Some("fs/readFile") => {
            let name = params.as_str().or_else(|| params[0].as_str());
            let path = PathBuf::from(name.unwrap_or_default());
            Question::Text(Some(path).filter(&inside).unwrap_or_else(|| NOWHERE.into()))
        }
        _ => return false,
    };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.listening.contains(&conn) {
            s.listening.push(conn);
        }
        s.asked.push(Asked {
            conn,
            id: message["id"].clone(),
            since: Instant::now(),
            question,
        });
    });
    true
}

pub fn forget(conn: u64) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.asked.retain(|a| a.conn != conn);
        s.listening.retain(|c| *c != conn);
        s.fenced.retain(|(c, _)| *c != conn);
    });
}

fn stamp(path: &Path) -> Value {
    match fs::with(|f| f.stamp(path)) {
        Some((len, time)) => json!(format!("{time}-{len}")),
        None => Value::Null,
    }
}

/// The files under `root`; `None` while folders are still being listed.
fn files(root: &Path) -> Option<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut complete = true;
    let mut entries = 0;
    let mut queue = VecDeque::from([root.to_path_buf()]);
    while let Some(dir) = queue.pop_front() {
        let Ok(items) = fs::list(&dir) else {
            continue;
        };
        complete &= fs::is_listed(&dir);
        for i in items {
            entries += 1;
            if entries > MAX_ENTRIES || out.len() >= MAX_FILES {
                return Some(out);
            }
            if i.dir {
                if !i.name.starts_with('.') && !fs::SKIPPED.contains(&i.name.as_str()) {
                    queue.push_back(i.path);
                }
            } else {
                out.push(i.path);
            }
        }
    }
    complete.then_some(out)
}

fn read(path: &Path) -> Option<Value> {
    match fs::read(path) {
        Err(e) if fs::is_pending(&e) => None,
        Ok(bytes) if bytes.len() <= MAX_FILE && !bytes.contains(&0) => {
            let text = match String::from_utf8(bytes) {
                Ok(s) => s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s),
                Err(e) => nex_core::Document::from_bytes(e.as_bytes()).text(),
            };
            Some(json!({"text": text, "stamp": stamp(path)}))
        }
        _ => Some(Value::Null),
    }
}

impl Asked {
    /// The answer, unless files have to be read or folders listed first.
    fn answer(&mut self) -> Option<Value> {
        match &mut self.question {
            Question::Files { root } => {
                let list = match files(root) {
                    None if self.since.elapsed() < PATIENCE => return None,
                    list => list.unwrap_or_default(),
                };
                let list: Vec<Value> = list
                    .iter()
                    .map(|p| json!({"uri": path_to_uri(p), "stamp": stamp(p)}))
                    .collect();
                Some(json!({"files": list}))
            }
            Question::List { paths } => {
                let lists: Vec<_> = paths.iter().map(|p| fs::list(p)).collect();
                let listed = |p: &PathBuf| !fs::is_dir(p) || fs::is_listed(p);
                if !paths.iter().all(listed) && self.since.elapsed() < PATIENCE {
                    return None;
                }
                let folders: Vec<Value> = lists
                    .into_iter()
                    .map(|l| match l {
                        Ok(items) => items.into_iter().map(|i| (i.name, json!(i.dir))).collect(),
                        Err(_) => Value::Null,
                    })
                    .collect();
                Some(json!({"folders": folders}))
            }
            Question::Text(path) => read(path).map(|v| match &v["text"] {
                Value::Null => json!(""),
                text => text.clone(),
            }),
            Question::Read { paths, texts } => {
                // what is asked for stays readable for a moment only
                for (path, text) in paths.iter().zip(texts.iter_mut()) {
                    if text.is_none() {
                        *text = read(path);
                    }
                }
                if texts.iter().any(Option::is_none) {
                    return None;
                }
                Some(json!({"files": texts}))
            }
        }
    }
}

/// Once a frame: answers what can be answered now. `focused`: the user is
/// in this page.
pub fn go_on(focused: bool) {
    let (asked, news) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let changes = fs::with(|f| f.changes());
        // back from another program, which may have changed files
        let back = focused && !std::mem::replace(&mut s.focused, focused);
        let news = if changes != s.told || back {
            s.told = changes;
            s.listening.clone()
        } else {
            Vec::new()
        };
        (std::mem::take(&mut s.asked), news)
    });
    for conn in news {
        let _ = super::post(conn, &json!({"jsonrpc": "2.0", "method": "nex/changed"}));
    }
    for mut a in asked {
        match a.answer() {
            Some(result) => {
                let v = json!({"jsonrpc": "2.0", "id": a.id, "result": result});
                let _ = super::post(a.conn, &v);
            }
            None => STATE.with(|s| s.borrow_mut().asked.push(a)),
        }
    }
}
