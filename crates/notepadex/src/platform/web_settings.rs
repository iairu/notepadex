//! What the web app keeps in IndexedDB beside its settings: see
//! `web_settings.js`. IndexedDB and the browser's encryption answer later
//! only, so both are read before the app starts ([`load`]).

use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/platform/web_settings.js")]
extern "C" {
    #[wasm_bindgen(js_name = copiesLoad, catch)]
    async fn copies_load() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = copyPut)]
    pub fn copy_put(name: &str, day: &str, text: &str);
    #[wasm_bindgen(js_name = copyRemove)]
    pub fn copy_remove(name: &str, day: &str);
    #[wasm_bindgen(js_name = secretsLoad, catch)]
    async fn secrets_load() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = secretSave, catch)]
    pub async fn secret_save(account: String, secret: String) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = secretRemove)]
    pub fn secret_remove(account: &str);
    #[wasm_bindgen(js_name = secretsStored)]
    pub fn secrets_stored() -> js_sys::Promise;
    #[wasm_bindgen(js_name = secretsWatch)]
    pub fn secrets_watch(changed: &JsValue);
}

/// The texts of a JavaScript list, or None when it failed.
fn texts(answer: Result<JsValue, JsValue>) -> Option<Vec<String>> {
    match answer {
        Ok(list) => js_sys::Array::from(&list)
            .iter()
            .map(|v| v.as_string())
            .collect(),
        Err(e) => {
            web_sys::console::warn_2(&"NotepadEX: not available in this browser:".into(), &e);
            None
        }
    }
}

/// Before anything reads a setting or an API key.
pub async fn load() {
    if let Some(copies) = texts(copies_load().await) {
        crate::good_copies::start(copies);
    }
    crate::agent::secrets::start(texts(secrets_load().await)).await;
}
