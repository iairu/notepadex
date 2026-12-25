//! The web app's installed extensions: their archives in the browser's
//! IndexedDB (`web_extensions.js`), unpacked into memory
//! ([`nex_core::fs::kept`]) before the app starts, so that the theme of one
//! is there from the first frame.

use js_sys::{Array, Uint8Array};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/platform/web_extensions.js")]
extern "C" {
    #[wasm_bindgen(js_name = extLoad, catch)]
    async fn ext_load(previous: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = extPut)]
    fn ext_put(id: &str, bytes: Uint8Array, keep_old: bool, done: &JsValue);
    #[wasm_bindgen(js_name = extSwap)]
    fn ext_swap(id: &str, done: &JsValue);
    #[wasm_bindgen(js_name = extRemove)]
    fn ext_remove(id: &str);
}

/// Unpacks the installed extensions, and the versions before them.
pub async fn load() {
    let mut store = nex_ext::Store::in_browser(Default::default());
    for previous in [false, true] {
        let stored = match ext_load(previous).await {
            Ok(stored) => stored.dyn_into::<Array>().unwrap_or_default(),
            Err(e) => {
                web_sys::console::warn_2(&"NotepadEX: no extensions could be read".into(), &e);
                continue;
            }
        };
        for archive in stored.iter() {
            let bytes = archive
                .dyn_into::<Uint8Array>()
                .unwrap_or_default()
                .to_vec();
            if let Err(e) = store.put_kept(&bytes, previous) {
                web_sys::console::warn_1(
                    &format!("NotepadEX: an extension is left out: {e}").into(),
                );
            }
        }
    }
}

/// What the page's script calls when it is done.
fn done(failed: impl FnOnce(String) + 'static) -> JsValue {
    Closure::once_into_js(move |why: String| {
        if !why.is_empty() {
            failed(why);
        }
    })
}

/// Keeps the `archive` of extension `id` for the next visits, and with
/// `keep_old` also the one it replaces; `failed` is told when the browser
/// does not store it.
pub fn keep(id: &str, archive: &[u8], keep_old: bool, failed: impl FnOnce(String) + 'static) {
    ext_put(id, Uint8Array::from(archive), keep_old, &done(failed));
}

/// Extension `id` went back to its previous version.
pub fn swap(id: &str, failed: impl FnOnce(String) + 'static) {
    ext_swap(id, &done(failed));
}

/// Extension `id` was uninstalled.
pub fn forget(id: &str) {
    ext_remove(id);
}
