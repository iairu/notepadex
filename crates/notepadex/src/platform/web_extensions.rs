//! The web app's installed extensions: their archives in the browser's
//! IndexedDB (`web_extensions.js`), unpacked into memory
//! ([`nex_core::fs::kept`]) before the app starts, so that the theme of one
//! is there from the first frame.

use js_sys::{Array, Uint8Array};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/platform/web_extensions.js")]
extern "C" {
    #[wasm_bindgen(js_name = extLoad, catch)]
    async fn ext_load() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = extPut)]
    fn ext_put(id: &str, bytes: Uint8Array, done: &JsValue);
    #[wasm_bindgen(js_name = extRemove)]
    fn ext_remove(id: &str);
}

/// Unpacks the installed extensions.
pub async fn load() {
    let stored = match ext_load().await {
        Ok(stored) => stored.dyn_into::<Array>().unwrap_or_default(),
        Err(e) => {
            web_sys::console::warn_2(&"NotepadEX: no extensions could be read".into(), &e);
            return;
        }
    };
    let mut store = nex_ext::Store::in_browser(Default::default());
    for archive in stored.iter() {
        let bytes = archive
            .dyn_into::<Uint8Array>()
            .unwrap_or_default()
            .to_vec();
        if let Err(e) = store.put_archive(&bytes) {
            web_sys::console::warn_1(&format!("NotepadEX: an extension is left out: {e}").into());
        }
    }
}

/// Keeps the `archive` of extension `id` for the next visits; `failed` is
/// told when the browser does not store it.
pub fn keep(id: &str, archive: &[u8], failed: impl FnOnce(String) + 'static) {
    let done = Closure::once_into_js(move |why: String| {
        if !why.is_empty() {
            failed(why);
        }
    });
    ext_put(id, Uint8Array::from(archive), &done);
}

/// Extension `id` was uninstalled.
pub fn forget(id: &str) {
    ext_remove(id);
}
