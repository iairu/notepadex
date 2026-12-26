//! The parts of the web app that load after it has started.
//!
//! The build (crates/nex-split) moves the functions and the fixed data that
//! the app does not need to start into `parts/`, and puts calls to
//! `loadPart` in front of the functions it moved. Nothing in the program's
//! own code asks for a part. See docs/WEB_PARTS.md.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/platform/parts.js")]
extern "C" {
    #[wasm_bindgen(js_name = startParts)]
    fn start_parts(exports: JsValue);
    #[wasm_bindgen(js_name = loadPart)]
    fn load_part(part: u32);
}

/// Gives parts.js the app, before anything else runs.
pub fn start() {
    start_parts(wasm_bindgen::exports());
    // `loadPart` must stay in the program for nex-split to find it, although
    // nothing calls it before that.
    if std::hint::black_box(false) {
        load_part(0);
    }
}
