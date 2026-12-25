//! The secrets of the web app. A browser has no credential store, so each is
//! encrypted (AES-256-GCM) with a key that the browser keeps and gives to no
//! one, not even to this page: `platform/web_settings.js`. That hides them
//! from whoever reads the browser's storage. It cannot hide them from a
//! script that runs in this page, which is why the page allows only its own
//! (`website/csp.mjs`).
//!
//! All are decrypted before the app starts and kept in memory. In a browser
//! that cannot encrypt (a page without https, some private windows) they
//! are only in memory: none is ever written as plain text. The link of Cloud
//! Sync is the exception ([`sync`]).

use crate::platform::{storage_get, storage_remove, storage_set, web_settings};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use wasm_bindgen::prelude::Closure;

/// Where earlier versions kept the secrets, as plain text.
const OLD: &str = "notepadex:apiKeys.json";

#[derive(Default)]
struct Secrets {
    all: HashMap<String, String>,
    /// The browser can encrypt.
    kept: bool,
}

static SECRETS: Mutex<Option<Secrets>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Secrets) -> R) -> R {
    let mut s = SECRETS.lock().unwrap_or_else(|e| e.into_inner());
    f(s.get_or_insert_default())
}

fn old() -> BTreeMap<String, String> {
    storage_get(OLD)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn forget_old(account: &str) {
    let mut all = old();
    if all.remove(account).is_none() {
        return;
    }
    if all.is_empty() {
        storage_remove(OLD);
    } else if let Ok(text) = serde_json::to_string(&all) {
        storage_set(OLD, &text);
    }
}

/// `stored`: account, secret, the next account... None: this browser cannot
/// encrypt. Then encrypts what an earlier version left as plain text.
pub async fn start(stored: Option<Vec<String>>) {
    let kept = stored.is_some();
    with(|s| {
        s.kept = kept;
        for [account, secret] in stored.unwrap_or_default().as_chunks().0 {
            s.all.insert(account.clone(), secret.clone());
        }
    });
    for (account, secret) in old() {
        with(|s| s.all.insert(account.clone(), secret.clone()));
        // removed only once the encrypted one is there
        if kept
            && web_settings::secret_save(account.clone(), secret)
                .await
                .is_ok()
        {
            forget_old(&account);
        }
    }
    sync::start(kept).await;
    watch();
}

/// Follows what other tabs of the browser save and remove.
fn watch() {
    let changed = Closure::<dyn Fn(String, Option<String>)>::new(|account, secret| {
        with(|s| match secret {
            Some(secret) => s.all.insert(account, secret),
            None => s.all.remove(&account),
        });
    });
    web_settings::secrets_watch(changed.as_ref());
    changed.forget();
}

/// Whether secrets outlive the page.
pub fn kept() -> bool {
    with(|s| s.kept)
}

pub fn read(account: &str) -> Option<String> {
    with(|s| s.all.get(account).cloned())
}

pub fn write(account: &str, secret: &str) -> Result<(), String> {
    let kept = with(|s| {
        s.all.insert(account.to_string(), secret.to_string());
        s.kept
    });
    if !kept {
        forget_old(account);
        return Ok(());
    }
    let (account, secret) = (account.to_string(), secret.to_string());
    wasm_bindgen_futures::spawn_local(async move {
        match web_settings::secret_save(account.clone(), secret).await {
            Ok(_) => forget_old(&account),
            Err(e) => {
                web_sys::console::warn_2(&"NotepadEX: a key was not saved:".into(), &e);
                crate::good_copies::note(
                    "The browser could not save the key. It works until you close this page."
                        .into(),
                );
            }
        }
    });
    Ok(())
}

pub fn delete(account: &str) -> Result<(), String> {
    with(|s| s.all.remove(account));
    web_settings::secret_remove(account);
    forget_old(account);
    Ok(())
}

/// The link of Cloud Sync and the key of its encryption, by the names that
/// `nex_sync::host` has for them. Linking leaves the page and comes back, so
/// where the browser cannot encrypt they are stored as plain text, as all
/// earlier versions did.
pub mod sync {
    use super::*;

    const NAMES: [&str; 2] = ["sync", "sync-key"];

    fn plain(name: &str) -> String {
        format!("notepadex.{name}.v1")
    }

    fn account(name: &str) -> String {
        format!("cloud-{name}")
    }

    /// Encrypts what is there as plain text. It is newer than an encrypted
    /// one: an earlier version, or a failed write, left it.
    pub(super) async fn start(kept: bool) {
        for name in NAMES.into_iter().filter(|_| kept) {
            if let Some(text) = storage_get(&plain(name)) {
                with(|s| s.all.insert(account(name), text.clone()));
                if web_settings::secret_save(account(name), text).await.is_ok() {
                    storage_remove(&plain(name));
                }
            }
        }
    }

    pub fn read(name: &str) -> Option<String> {
        if kept() {
            super::read(&account(name))
        } else {
            storage_get(&plain(name))
        }
    }

    pub fn write(name: &str, text: &str) {
        if !kept() {
            storage_set(&plain(name), text);
            return;
        }
        with(|s| s.all.insert(account(name), text.to_string()));
        let (name, text) = (name.to_string(), text.to_string());
        wasm_bindgen_futures::spawn_local(async move {
            match web_settings::secret_save(account(&name), text.clone()).await {
                Ok(_) => storage_remove(&plain(&name)),
                // better than to lose the link
                Err(_) => {
                    storage_set(&plain(&name), &text);
                }
            }
        });
    }

    pub fn delete(name: &str) {
        with(|s| s.all.remove(&account(name)));
        storage_remove(&plain(name));
        web_settings::secret_remove(&account(name));
    }
}
