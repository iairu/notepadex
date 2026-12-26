//! The web app's sessions in the browser's IndexedDB, which holds far more
//! than its local storage (about 5 MB). Each tab of the browser has its own;
//! a new one goes on with those of the tabs that were closed. See
//! `web_store.js` for the stored form.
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
    #[wasm_bindgen(js_name = storeTake)]
    fn store_take(place: &str);
    #[wasm_bindgen(js_name = storeSave)]
    fn store_save(
        json: &str,
        blank: bool,
        held: &Array,
        keys: &Array,
        texts: &Array,
        done: &JsValue,
    );
    #[wasm_bindgen(js_name = storeLocally)]
    fn store_locally(json: &str) -> bool;
}

/// How a [`save`] ended.
#[derive(Clone, Copy, PartialEq)]
pub enum Outcome {
    Stored,
    /// The stored texts are gone (the site's data was cleared): the session
    /// must be saved again, with every text.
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
    /// This tab's place in the storage (see `web_store.js`).
    place: String,
    /// The places that are stored or have an open tab.
    places: Vec<String>,
    /// The sessions to go on with, by place.
    loaded: Vec<(String, Session)>,
    /// The places, but for this one, whose documents came here.
    taken: Vec<String>,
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

/// Reads the sessions to go on with, for [`take_loaded`].
pub async fn load() {
    match store_load().await {
        Ok(found) => {
            let found = Array::from(&found);
            let list = |v: JsValue| Array::from(&v).iter().collect::<Vec<JsValue>>();
            state(|s| {
                s.usable = found.get(0).is_truthy();
                s.place = found.get(1).as_string().unwrap_or_default();
                let places = list(found.get(2));
                s.places = places.iter().filter_map(|p| p.as_string()).collect();
                s.loaded = list(found.get(3)).iter().filter_map(session_of).collect();
            });
        }
        Err(e) => web_sys::console::warn_2(&"NotepadEX: the storage is not available".into(), &e),
    }
}

/// A stored session and its place. One that cannot be read stays stored.
fn session_of(stored: &JsValue) -> Option<(String, Session)> {
    let parts = stored.dyn_ref::<Array>()?;
    let place = parts.get(0).as_string()?;
    let mut session = Session::from_json(&parts.get(1).as_string()?, "")?;
    let Ok(keys) = parts.get(2).dyn_into::<Array>() else {
        // from the local storage, with its texts
        return Some((place, session));
    };
    let texts = parts.get(3).dyn_into::<Array>().ok()?;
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
    Some((place, session))
}

/// The sessions read by [`load`]: this tab's own, or those of closed tabs,
/// the newest first. They are deleted once this tab's session is stored.
pub fn take_loaded() -> Vec<Session> {
    let (loaded, own) = state(|s| (std::mem::take(&mut s.loaded), s.place.clone()));
    let take = |(place, session): (String, Session)| {
        if place != own {
            store_take(&place);
            state(|s| s.taken.push(place));
        }
        session
    };
    loaded.into_iter().map(take).collect()
}

/// This tab's place in the storage.
pub fn place() -> String {
    state(|s| s.place.clone())
}

/// The places whose documents came here, and all that are stored or have an
/// open tab.
pub fn places() -> (Vec<String>, Vec<String>) {
    state(|s| (s.taken.clone(), s.places.clone()))
}

/// Without IndexedDB: stores the session, with its texts.
pub fn save_locally(session: &Session) -> bool {
    store_locally(&session.to_json())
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
/// `blank`: it has no document worth keeping.
pub fn save(session: &Session, blank: bool, fresh: Vec<(String, String)>) {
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
    store_save(&session.to_json(), blank, &held, &keys, &texts, &done);
}

/// How the last [`save`] ended, once it has.
pub fn outcome() -> Option<Outcome> {
    state(|s| s.outcome.take())
}
