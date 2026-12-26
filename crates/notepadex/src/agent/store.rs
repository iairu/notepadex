//! The threads kept between runs: one JSON file each in `agentThreads`
//! in the settings folder, on this computer only (in the web app, in the
//! browser's IndexedDB).
//!
//! What a checkpoint kept of the files is not saved, nor what waits for
//! an answer: a call that waited or ran when NotepadEX closed is marked
//! as interrupted, and Continue lets the model go on from there.

use super::condense::Condensed;
use super::copies::Tree;
use super::jobs::Place;
use super::{Call, CallState, Entry, Thread};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The most threads kept.
pub(super) const MAX_THREADS: usize = 100;
const INTERRUPTED: &str = "Interrupted: NotepadEX was closed.";

pub(super) fn dir() -> PathBuf {
    crate::app::config_dir().join("agentThreads")
}

pub(super) fn now() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Changes when the thread has something new to save.
pub(super) fn stamp(t: &Thread) -> u64 {
    use std::hash::{Hash, Hasher};
    let decided = t
        .calls
        .iter()
        .filter(|c| !matches!(c.state, CallState::Waiting | CallState::Running))
        .count();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        t.entries.len(),
        t.messages.len(),
        t.condensed.len(),
        decided,
        &t.title,
        t.acp_busy,
        &t.session,
        &t.agent_model,
        t.trees.iter().map(|t| &t.base).collect::<Vec<_>>(),
    )
        .hash(&mut h);
    h.finish()
}

pub(super) fn to_json(t: &Thread) -> Value {
    let entries: Vec<Value> = t
        .entries
        .iter()
        .map(|e| match e {
            Entry::User(s) => json!({ "user": s }),
            Entry::Assistant { thinking, text } => {
                json!({ "assistant": text, "thinking": thinking })
            }
            Entry::Call(i) => json!({ "call": i }),
            Entry::Note(s) => json!({ "note": s }),
            Entry::Error(s) => json!({ "error": s }),
            Entry::Condensed(s) => json!({ "condensed": s }),
        })
        .collect();
    let calls: Vec<Value> = t
        .calls
        .iter()
        .map(|c| {
            let (state, result) = match &c.state {
                CallState::Waiting | CallState::Running => ("interrupted", ""),
                CallState::Done(r) => ("done", r.as_str()),
                CallState::Failed(e) => ("failed", e.as_str()),
                CallState::Denied => ("denied", ""),
            };
            json!({
                "title": c.title, "id": c.id, "name": c.name, "args": c.args,
                "state": state, "result": result, "external": c.external, "diffs": c.diffs,
            })
        })
        .collect();
    json!({
        "version": 1,
        "updated": t.updated,
        "title": t.title,
        "messages": t.messages,
        "entries": entries,
        "calls": calls,
        "round": t.round,
        "tokens": t.tokens,
        "condensed": t.condensed.iter().map(|c| json!({ "upto": c.upto, "summary": c.summary })).collect::<Vec<_>>(),
        "external": t.external,
        "session": t.session.as_ref().or(t.resume.as_ref()),
        "folder": t.folder,
        "agentModel": t.agent_model,
        "contextSize": t.context_size,
        "ownCopy": t.place == Some(Place::Copy),
        "copy": t.copy_id,
        "trees": t.trees.iter().map(Tree::to_json).collect::<Vec<_>>(),
    })
}

pub(super) fn from_json(v: &Value) -> Option<Thread> {
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let calls: Vec<Call> = v["calls"]
        .as_array()?
        .iter()
        .map(|c| Call {
            title: s(&c["title"]),
            id: s(&c["id"]),
            name: s(&c["name"]),
            args: c["args"].clone(),
            state: match c["state"].as_str().unwrap_or_default() {
                "done" => CallState::Done(s(&c["result"])),
                "failed" => CallState::Failed(s(&c["result"])),
                "denied" => CallState::Denied,
                _ => CallState::Failed(INTERRUPTED.into()),
            },
            external: c["external"].as_bool().unwrap_or(false),
            diffs: serde_json::from_value(c["diffs"].clone()).unwrap_or_default(),
            ..Call::default()
        })
        .collect();
    let entries: Vec<Entry> = v["entries"]
        .as_array()?
        .iter()
        .filter_map(|e| {
            let text = |k: &str| e[k].as_str().map(str::to_string);
            if let Some(i) = e["call"].as_u64() {
                return (i < calls.len() as u64).then_some(Entry::Call(i as usize));
            }
            text("user")
                .map(Entry::User)
                .or_else(|| {
                    text("assistant").map(|t| Entry::Assistant {
                        thinking: text("thinking").unwrap_or_default(),
                        text: t,
                    })
                })
                .or_else(|| text("note").map(Entry::Note))
                .or_else(|| text("error").map(Entry::Error))
                .or_else(|| text("condensed").map(Entry::Condensed))
        })
        .collect();
    if entries.is_empty() {
        return None;
    }
    let messages = v["messages"].as_array()?.clone();
    let condensed = v["condensed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(Condensed {
                upto: c["upto"].as_u64()? as usize,
                summary: c["summary"].as_str()?.to_string(),
            })
        })
        .filter(|c| c.upto <= messages.len())
        .collect();
    // (a folder's name of ours, not a path)
    let copy_id = Some(s(&v["copy"]))
        .filter(|c| c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .unwrap_or_default();
    let at = super::copies::root().join(&copy_id);
    let trees: Vec<Tree> = v["trees"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Tree::from_json)
        .collect();
    let there = |t: &Tree| t.dir.starts_with(&at) && t.dir.is_dir() && t.repo.is_dir();
    let trees = if copy_id.is_empty() || !trees.iter().all(there) {
        Vec::new()
    } else {
        trees
    };
    let mut t = Thread {
        title: s(&v["title"]),
        place: Some(if v["ownCopy"] == true {
            Place::Copy
        } else {
            Place::Project
        }),
        copy_id,
        trees,
        restored: true,
        // the system prompt is made anew, so Claude's thinking so far is
        // not sent again
        thinking_from: messages.len(),
        messages,
        entries,
        round: v["round"]
            .as_u64()
            .map(|r| r as usize)
            .filter(|&r| r <= calls.len()),
        calls,
        tokens: v["tokens"].as_u64().unwrap_or(0),
        condensed,
        external: v["external"].as_str().map(str::to_string),
        resume: v["session"].as_str().map(str::to_string),
        folder: v["folder"].as_str().map(str::to_string),
        agent_model: v["agentModel"].as_str().map(str::to_string),
        context_size: v["contextSize"].as_u64().unwrap_or(0),
        updated: v["updated"].as_u64().unwrap_or(0),
        ..Thread::default()
    };
    // the round being decided when NotepadEX closed
    t.close_round(INTERRUPTED);
    Some(t)
}

#[cfg(not(target_arch = "wasm32"))]
fn file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

#[cfg(not(target_arch = "wasm32"))]
fn keep(dir: &Path, id: &str, text: String) {
    if std::fs::create_dir_all(dir).is_ok() {
        let _ = nex_core::safe_write::write_quick(file(dir, id), text);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn forget(dir: &Path, id: &str) {
    let _ = std::fs::remove_file(file(dir, id));
}

#[cfg(target_arch = "wasm32")]
fn keep(_: &Path, id: &str, text: String) {
    super::web::keep_thread(id, &text);
}

#[cfg(target_arch = "wasm32")]
fn forget(_: &Path, id: &str) {
    super::web::forget_thread(id);
}

/// Saves a thread that has something new; gives it its file's name the
/// first time.
pub(super) fn save(dir: &Path, t: &mut Thread) {
    let stamp = stamp(t);
    if t.entries.is_empty() || t.saved == stamp {
        return;
    }
    t.saved = stamp;
    t.updated = now();
    if t.file.is_empty() {
        t.file = format!("{:013}-{}-{}", t.updated, super::process_id(), t.serial);
    }
    keep(dir, &t.file, to_json(t).to_string());
}

pub(super) fn delete(dir: &Path, t: &Thread) {
    if !t.file.is_empty() {
        forget(dir, &t.file);
    }
}

/// The threads saved, the latest first.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn load(dir: &Path) -> Vec<Thread> {
    let files = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "json" {
                return None;
            }
            let id = path.file_stem()?.to_string_lossy().into_owned();
            Some((id, std::fs::read_to_string(&path).ok()?))
        });
    from_saved(dir, files)
}

/// The threads of `saved` (id and JSON), the latest first; those over
/// [`MAX_THREADS`] are deleted.
pub(super) fn from_saved(dir: &Path, saved: impl Iterator<Item = (String, String)>) -> Vec<Thread> {
    let mut out: Vec<Thread> = saved
        .filter_map(|(id, text)| {
            let mut t = from_json(&serde_json::from_str(&text).ok()?)?;
            t.file = id;
            t.saved = stamp(&t);
            Some(t)
        })
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t.updated));
    let mut n = 0;
    out.retain(|t| {
        n += 1;
        // (one with a copy may have changes to review)
        let keep = n <= MAX_THREADS || !t.trees.is_empty();
        if !keep {
            delete(dir, t);
        }
        keep
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_come_back_after_quitting() {
        let dir = std::env::temp_dir().join(format!("nex-threads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let call = |id: &str, state| Call {
            id: id.into(),
            name: "edit_file".into(),
            title: "Edit a.txt".into(),
            args: json!({ "path": "a.txt" }),
            state,
            ..Call::default()
        };
        let mut t = Thread {
            title: "Fix it".into(),
            messages: vec![
                json!({ "role": "system", "content": "s" }),
                json!({ "role": "user", "content": "Fix it" }),
                json!({ "role": "assistant", "content": "", "tool_calls": [] }),
            ],
            entries: vec![
                Entry::User("Fix it".into()),
                Entry::Condensed("sum".into()),
                Entry::Assistant {
                    thinking: "hm".into(),
                    text: "On it".into(),
                },
                Entry::Call(0),
                Entry::Call(1),
            ],
            calls: vec![
                call("c0", CallState::Done("ok".into())),
                call("c1", CallState::Waiting),
            ],
            round: Some(0),
            condensed: vec![Condensed {
                upto: 1,
                summary: "sum".into(),
            }],
            external: None,
            session: Some("sid".into()),
            ..Thread::default()
        };
        save(&dir, &mut t);
        // nothing new: not written again
        let at = t.updated;
        save(&dir, &mut t);
        assert_eq!(t.updated, at);

        let mut back = load(&dir);
        assert_eq!(back.len(), 1);
        let b = back.remove(0);
        assert_eq!((b.title.as_str(), b.file.as_str()), ("Fix it", &*t.file));
        assert_eq!(b.entries.len(), 5);
        assert_eq!(b.condensed, t.condensed);
        assert_eq!(b.calls[0].state, CallState::Done("ok".into()));
        assert_eq!(b.calls[1].state, CallState::Failed(INTERRUPTED.into()));
        assert_eq!(b.resume.as_deref(), Some("sid"));
        // the model is told both results, so that it can go on
        assert_eq!(b.round, None);
        assert_eq!(b.messages.len(), 5);
        assert_eq!(b.messages[3]["content"], "ok");
        assert_eq!(b.messages[4]["tool_call_id"], "c1");
        assert!(b.can_continue());

        delete(&dir, &b);
        assert!(load(&dir).is_empty());
        // a damaged file is passed over
        std::fs::write(dir.join("x.json"), "{").unwrap();
        assert!(load(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
