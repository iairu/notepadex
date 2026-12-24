//! The web app's grammars that are fetched when a document first needs
//! one (C#, Swift, SQL, Ada...: [`grammars::on_demand`]).
//!
//! Each is a WebAssembly side module (`grammars/<name>.wasm` next to the
//! app, built by `wasm/build-grammars.mjs`): the grammar's C compiled as
//! position-independent code. `ondemand.js` links it into the running app:
//! its data goes into the app's memory and its functions into the app's
//! function table, so the language it hands back is an ordinary tree-sitter
//! language that the app's own tree-sitter parses with, as if it had been
//! linked in from the start. The module's C allocates with the app's
//! allocator, which this module exports for it.
//!
//! Until a grammar is loaded, [`get`] says [`Status::Loading`] and the
//! document is drawn without colours; the wake set with [`set_wake`] asks
//! for a repaint once it is.
//!
//! The grammars of installed extensions ([`of_extension`]) are other
//! people's code: `sandbox.js` runs each in a memory of its own.
//!
//! [`grammars::on_demand`]: crate::grammars::on_demand

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tree_sitter::Language;
use tree_sitter_language::LanguageFn;
use wasm_bindgen::prelude::*;

/// A loaded grammar: its language and the queries its module brought.
pub(crate) struct Loaded {
    pub language: Language,
    pub highlights: String,
    pub injections: String,
}

/// Where a grammar is.
pub(crate) enum Status {
    /// Being fetched.
    Loading,
    Ready(Rc<Loaded>),
    /// It could not be fetched or linked (offline, say), with why.
    Failed(String),
}

impl Status {
    fn copy(&self) -> Status {
        match self {
            Status::Loading => Status::Loading,
            Status::Ready(l) => Status::Ready(l.clone()),
            Status::Failed(e) => Status::Failed(e.clone()),
        }
    }
}

thread_local! {
    /// The grammars of extensions, by name and a hash of their module: an
    /// updated extension brings another one.
    static OF_EXTENSIONS: RefCell<HashMap<(String, u64), Status>> = RefCell::new(HashMap::new());
    static GRAMMARS: RefCell<HashMap<&'static str, Status>> = RefCell::new(HashMap::new());
    static WAKE: RefCell<Option<Arc<dyn Fn() + Send + Sync>>> = const { RefCell::new(None) };
}

/// What is called when a grammar has been loaded (or has failed to).
pub(crate) fn set_wake(wake: Arc<dyn Fn() + Send + Sync>) {
    WAKE.with(|w| *w.borrow_mut() = Some(wake));
}

/// The grammar called `name`, fetching it the first time it is asked for.
pub(crate) fn get(name: &'static str) -> Status {
    let known = GRAMMARS.with(|g| g.borrow().get(name).map(Status::copy));
    if let Some(status) = known {
        return status;
    }
    GRAMMARS.with(|g| g.borrow_mut().insert(name, Status::Loading));
    wasm_bindgen_futures::spawn_local(async move {
        let status = match load(name).await {
            Ok(loaded) => Status::Ready(Rc::new(loaded)),
            Err(e) => Status::Failed(e),
        };
        GRAMMARS.with(|g| g.borrow_mut().insert(name, status));
        wake();
    });
    Status::Loading
}

fn wake() {
    if let Some(wake) = WAKE.with(|w| w.borrow().clone()) {
        wake();
    }
}

/// The grammar `name` of an extension, whose module is `wasm`, starting it
/// the first time it is asked for.
pub(crate) fn of_extension(name: &str, wasm: &[u8]) -> Status {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    wasm.hash(&mut h);
    let key = (name.to_string(), h.finish());
    if let Some(status) = OF_EXTENSIONS.with(|g| g.borrow().get(&key).map(Status::copy)) {
        return status;
    }
    OF_EXTENSIONS.with(|g| g.borrow_mut().insert(key.clone(), Status::Loading));
    let bytes = js_sys::Uint8Array::from(wasm);
    wasm_bindgen_futures::spawn_local(async move {
        let started = load_sandboxed(
            &key.0,
            bytes,
            wasm_bindgen::memory(),
            wasm_bindgen::function_table(),
            wasm_bindgen::exports(),
        )
        .await;
        let status = match loaded(&key.0, started) {
            Ok(loaded) => Status::Ready(Rc::new(loaded)),
            Err(e) => Status::Failed(e),
        };
        OF_EXTENSIONS.with(|g| g.borrow_mut().insert(key, status));
        wake();
    });
    Status::Loading
}

/// What [`Grammar::language`](crate::grammars::Grammar::language) is for a
/// grammar fetched on demand. The registry never calls it (it takes the
/// language from [`get`]); anything else gets a stand-in, the JSON
/// grammar, which no query of these grammars fits.
pub fn not_loaded() -> Language {
    Language::new(tree_sitter_json::LANGUAGE)
}

#[wasm_bindgen(module = "/src/ondemand.js")]
extern "C" {
    #[wasm_bindgen(js_name = loadGrammar, catch)]
    async fn load_grammar(
        name: &str,
        memory: JsValue,
        table: JsValue,
        exports: JsValue,
    ) -> Result<JsValue, JsValue>;
}

#[wasm_bindgen(module = "/src/sandbox.js")]
extern "C" {
    #[wasm_bindgen(js_name = loadSandboxed, catch)]
    async fn load_sandboxed(
        name: &str,
        bytes: js_sys::Uint8Array,
        memory: JsValue,
        table: JsValue,
        exports: JsValue,
    ) -> Result<JsValue, JsValue>;
}

async fn load(name: &str) -> Result<Loaded, String> {
    let result = load_grammar(
        name,
        wasm_bindgen::memory(),
        wasm_bindgen::function_table(),
        wasm_bindgen::exports(),
    )
    .await;
    loaded(name, result)
}

/// What `ondemand.js` or `sandbox.js` answered.
fn loaded(name: &str, result: Result<JsValue, JsValue>) -> Result<Loaded, String> {
    let result = result.map_err(|e| {
        e.as_string()
            .or_else(|| {
                js_sys::Reflect::get(&e, &"message".into())
                    .ok()
                    .and_then(|m| m.as_string())
            })
            .unwrap_or_else(|| format!("{e:?}"))
    })?;
    let field =
        |key: &str| js_sys::Reflect::get(&result, &key.into()).unwrap_or(JsValue::UNDEFINED);
    let pointer = field("language")
        .as_f64()
        .filter(|p| *p > 0.0)
        .ok_or_else(|| format!("{name}.wasm gave no language"))? as usize;
    Ok(Loaded {
        language: language_at(pointer),
        highlights: field("highlights").as_string().unwrap_or_default(),
        injections: field("injections").as_string().unwrap_or_default(),
    })
}

/// The tree-sitter language whose `TSLanguage` is at `pointer` (in the
/// app's memory, where the module's data went). `Language` is only made
/// from a function that returns the pointer, so one returns it.
fn language_at(pointer: usize) -> Language {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn next() -> *const () {
        NEXT.load(Ordering::SeqCst) as *const ()
    }
    NEXT.store(pointer, Ordering::SeqCst);
    // SAFETY: `next` returns a TSLanguage that the module's
    // `tree_sitter_<name>()` returned, which lives as long as the app.
    Language::new(unsafe { LanguageFn::from_raw(next) })
}

// The C library of tree-sitter for wasm32 (its Rust allocator), which the
// grammars' modules import: a scanner's state is freed by the same
// allocator that tree-sitter uses.
extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn realloc(pointer: *mut c_void, size: usize) -> *mut c_void;
    fn free(pointer: *mut c_void);
}

#[doc(hidden)]
#[wasm_bindgen(js_name = __nex_grammar_malloc)]
pub fn grammar_malloc(size: usize) -> usize {
    // SAFETY: the C library's malloc.
    unsafe { malloc(size) as usize }
}

#[doc(hidden)]
#[wasm_bindgen(js_name = __nex_grammar_calloc)]
pub fn grammar_calloc(count: usize, size: usize) -> usize {
    // SAFETY: the C library's calloc.
    unsafe { calloc(count, size) as usize }
}

#[doc(hidden)]
#[wasm_bindgen(js_name = __nex_grammar_realloc)]
pub fn grammar_realloc(pointer: usize, size: usize) -> usize {
    // SAFETY: a pointer that the module got from malloc, calloc or realloc.
    unsafe { realloc(pointer as *mut c_void, size) as usize }
}

#[doc(hidden)]
#[wasm_bindgen(js_name = __nex_grammar_free)]
pub fn grammar_free(pointer: usize) {
    // SAFETY: a pointer that the module got from malloc, calloc or realloc.
    unsafe { free(pointer as *mut c_void) }
}

/// Room in the app's memory for a module's data or its stack, zeroed (as
/// its uninitialised data must be) and never freed: a grammar stays loaded.
#[doc(hidden)]
#[wasm_bindgen(js_name = __nex_grammar_reserve)]
pub fn grammar_reserve(size: usize, align: usize) -> usize {
    let Ok(layout) = std::alloc::Layout::from_size_align(size.max(1), align.max(1)) else {
        return 0;
    };
    // SAFETY: the layout's size is not zero.
    unsafe { std::alloc::alloc_zeroed(layout) as usize }
}
