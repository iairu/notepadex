//! The web app's session in the browser's IndexedDB, which holds far more
//! than its local storage (about 5 MB). See `web_store.js` for the stored
//! form.
//!
//! IndexedDB answers later only: the session is read before the app starts
//! ([`load`]), and [`save`] tells how it went through [`outcome`].

use js_sys::{Array, Uint8Array};
use nex_session::Session;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/platform/web_store.js")]
extern "C" {
    #[wasm_bindgen(js_name = storeLoad, catch)]
    async fn store_load() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = storeSave)]
    fn store_save(json: &str, held: &Array, keys: &Array, texts: &Array, done: &JsValue);
}

/// How a [`save`] ended.
#[derive(Clone, Copy, PartialEq)]
pub enum Outcome {
    Stored,
    /// Another tab of the browser replaced the session: it must be saved
    /// again, with every text.
    Again,
    Failed,
}

#[derive(Default)]
struct State {
    /// Sets the keys of this visit apart from those of any other.
    visit: String,
    /// IndexedDB could be read when the app started. Otherwise it is left
    /// alone: it may hold documents that were not brought back.
    usable: bool,
    loaded: Option<Session>,
    /// The keys of the texts that are stored.
    held: HashSet<String>,
    /// Counts the saves: only the end of the last one matters.
    saves: u64,
    outcome: Option<Outcome>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Reads the session of the last visit, for [`take_loaded`].
pub async fn load() {
    match store_load().await {
        Ok(stored) => {
            let session = session_of(&stored);
            state(|s| {
                s.usable = true;
                s.loaded = session;
            });
        }
        Err(e) => web_sys::console::warn_2(&"NotepadEX: IndexedDB is not available".into(), &e),
    }
}

fn session_of(stored: &JsValue) -> Option<Session> {
    let parts = stored.dyn_ref::<Array>()?;
    let mut session = Session::from_json(&parts.get(0).as_string()?, "")?;
    let keys = parts.get(1).dyn_into::<Array>().ok()?;
    let texts = parts.get(2).dyn_into::<Array>().ok()?;
    let by_key: HashMap<String, JsValue> = keys
        .iter()
        .filter_map(|k| k.as_string())
        .zip(texts.iter())
        .collect();
    for t in &mut session.tabs {
        t.text = t.text.take().and_then(|key| {
            let bytes = by_key.get(&key)?.dyn_ref::<Uint8Array>()?.to_vec();
            String::from_utf8(bytes).ok()
        });
    }
    Some(session)
}

/// The session read by [`load`].
pub fn take_loaded() -> Option<Session> {
    state(|s| s.loaded.take())
}

/// Whether the session goes to IndexedDB.
pub fn usable() -> bool {
    state(|s| s.usable)
}

/// The key of a text; `name` tells it from the others of this visit.
pub fn key(name: &str) -> String {
    state(|s| {
        if s.visit.is_empty() {
            s.visit = crate::session::new_id();
        }
        format!("{}.{name}", s.visit)
    })
}

/// Whether the text with this key is stored.
pub fn holds(key: &str) -> bool {
    state(|s| s.held.contains(key))
}

/// Begins to store `session`, whose texts are keys. `fresh` has the texts
/// that are not stored yet.
pub fn save(session: &Session, fresh: Vec<(String, String)>) {
    let all: HashSet<String> = session.tabs.iter().filter_map(|t| t.text.clone()).collect();
    let (keys, texts) = (Array::new(), Array::new());
    let mut held = all.clone();
    for (key, text) in fresh {
        held.remove(&key);
        keys.push(&key.into());
        texts.push(&Uint8Array::from(text.as_bytes()));
    }
    let held: Array = held.iter().map(|k| JsValue::from_str(k)).collect();
    let number = state(|s| {
        s.saves += 1;
        s.outcome = None;
        s.saves
    });
    let done = Closure::once_into_js(move |end: u32| {
        let outcome = match end {
            0 => Outcome::Stored,
            1 => Outcome::Again,
            _ => Outcome::Failed,
        };
        state(|s| {
            match outcome {
                Outcome::Stored => s.held = all,
                Outcome::Again => s.held.clear(),
                // nothing changed
                Outcome::Failed => {}
            }
            if s.saves == number {
                s.outcome = Some(outcome);
            }
        });
        super::web::repaint();
    });
    store_save(&session.to_json(), &held, &keys, &texts, &done);
}

/// How the last [`save`] ended, once it has.
pub fn outcome() -> Option<Outcome> {
    state(|s| s.outcome.take())
}
