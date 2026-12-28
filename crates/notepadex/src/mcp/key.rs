//! The key an assistant must send to use the MCP server: without it, any
//! program on this computer could read the open documents.
//!
//! It is made the first time it is needed, and kept in the system's
//! credential store, or where there is none in a file only the user can
//! read. `keys/mcp-key` in the settings folder says which: `store <id>` or
//! `key <the key>`. All windows look there, so a new key made in one of them
//! holds in the others at once.

use crate::vault;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const NOTE: &str = "mcp-key";
/// How long a key that could not be read is not asked for again.
const AGAIN: Duration = Duration::from_secs(60);

/// The variable `--mcp-stdio` gets the key in.
pub const VARIABLE: &str = "NOTEPADEX_MCP_KEY";

struct Known {
    /// The note that led to it.
    note: String,
    key: Result<String, String>,
    at: Instant,
}

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

fn account(id: &str) -> String {
    format!("mcp-key-{id}")
}

/// The key; made now when there is none. May wait for the credential store.
pub fn get() -> Result<String, String> {
    if cfg!(test) {
        return Ok("test-key".into());
    }
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let Some(note) = vault::read_note(NOTE) else {
        return make(&mut known);
    };
    if let Some(k) = known.as_ref().filter(|k| k.note == note) {
        if k.key.is_ok() || k.at.elapsed() < AGAIN {
            return k.key.clone();
        }
    }
    let key = match note.split_once(' ') {
        Some(("key", key)) => Ok(key.to_owned()),
        // a new one would shut out the assistants that are set up
        Some(("store", id)) => vault::read_secret(&account(id)).ok_or_else(|| {
            format!(
                "The MCP server's key could not be read from {}, so nothing can connect. \
                 New Key makes another one.",
                vault::store_name()
            )
        }),
        _ => return make(&mut known),
    };
    *known = Some(Known {
        note,
        key: key.clone(),
        at: Instant::now(),
    });
    key
}

/// Makes another key: the one before no longer opens anything.
pub fn renew() -> Result<String, String> {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let old = vault::read_note(NOTE);
    let key = make(&mut known)?;
    if let Some(id) = old.as_deref().and_then(|n| n.strip_prefix("store ")) {
        let account = account(id);
        crate::agent::secrets::apart(move || crate::agent::secrets::delete_password(&account));
    }
    Ok(key)
}

fn make(known: &mut Option<Known>) -> Result<String, String> {
    let failed = |why: String| format!("The MCP server's key could not be made: {why}");
    let random = || vault::random::<32>().ok_or_else(|| failed("no random numbers".into()));
    let key = vault::hex(&random()?);
    let id = vault::hex(&random()?[..8]);
    let note = match vault::store_secret(&account(&id), &key, "NotepadEX MCP server key") {
        true => format!("store {id}"),
        false => format!("key {key}"),
    };
    vault::write_note(NOTE, &note).map_err(|e| failed(e.to_string()))?;
    *known = Some(Known {
        note,
        key: Ok(key.clone()),
        at: Instant::now(),
    });
    Ok(key)
}

/// What is wrong with the key, as far as it is known. Never waits.
pub fn problem() -> Option<String> {
    let known = KNOWN.try_lock().ok()?;
    known.as_ref()?.key.as_ref().err().cloned()
}

/// Compares in a time that doesn't depend on where they differ.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
