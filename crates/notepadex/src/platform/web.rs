//! The web side: the browser's file picker, downloads and local storage.
//!
//! Chromium browsers open folders and files in place (see `web_fs.rs`).
//! In the others there is no file system to save into: opening reads the
//! chosen files into memory and saving hands the file back as a download
//! (or through the share sheet in an app on an iPhone home screen). The
//! open documents are kept in the browser's IndexedDB between visits (see
//! `session.rs` and `web_store.rs`).

use crate::app::App;
use crate::session;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use wasm_bindgen::prelude::*;

use super::web_fs;
pub use super::web_fs::{
    close_once_saved, has_folders, is_waiting, pick_folder as pick_folder_then, with_files,
};

/// True in the web app.
pub const IS_WEB: bool = true;

#[wasm_bindgen(module = "/src/platform/web.js")]
extern "C" {
    #[wasm_bindgen(js_name = pickFiles)]
    fn pick_files(deliver: &JsValue, done: &JsValue);
    #[wasm_bindgen(js_name = saveFile)]
    fn save_file(name: &str, bytes: &[u8]);
    #[wasm_bindgen(js_name = askName)]
    fn ask_name(title: &str, suggestion: &str) -> Option<String>;
    #[wasm_bindgen(js_name = storageGet)]
    pub fn storage_get(key: &str) -> Option<String>;
    #[wasm_bindgen(js_name = storageSet)]
    pub fn storage_set(key: &str, value: &str) -> bool;
    #[wasm_bindgen(js_name = storageRemove)]
    pub fn storage_remove(key: &str);
    #[wasm_bindgen(js_name = localClockSecs)]
    fn local_clock_secs() -> f64;
    #[wasm_bindgen(js_name = setTitle)]
    pub fn set_title(title: &str);
    #[wasm_bindgen(js_name = setPageColours)]
    pub fn set_page_colours(background: &str, text: &str);
    #[wasm_bindgen(js_name = isTouchDevice)]
    pub fn is_touch_device() -> bool;
    #[wasm_bindgen(js_name = printPdf)]
    fn print_pdf_js(bytes: &[u8]) -> bool;
    #[wasm_bindgen(js_name = browserLanguage)]
    pub fn language() -> String;
    #[wasm_bindgen(js_name = openUrl)]
    fn open_url_js(url: &str) -> bool;
    #[wasm_bindgen(js_name = readClipboardType)]
    fn read_clipboard_type(mime: &str, deliver: &JsValue);
    #[wasm_bindgen(js_name = writeClipboardHtml)]
    fn write_clipboard_html(text: &str, html: &str) -> bool;
    #[wasm_bindgen(js_name = guardUnload)]
    fn guard_unload(dirty: &JsValue);
    #[wasm_bindgen(js_name = fetchFont)]
    fn fetch_font(url: &str, deliver: &JsValue);
    #[wasm_bindgen(js_name = fetchPair)]
    fn fetch_pair_js(first: &str, second: &str, deliver: &JsValue);
    #[wasm_bindgen(js_name = httpSend)]
    fn http_send_js(
        method: &str,
        url: &str,
        headers: &str,
        body: Option<Vec<u8>>,
        follow: bool,
        timeout_ms: f64,
        deliver: &JsValue,
    ) -> JsValue;
    #[wasm_bindgen(js_name = httpCancel)]
    fn http_cancel_js(call: &JsValue);
    #[wasm_bindgen(js_name = socketOpen)]
    fn socket_open_js(url: &str, protocols: &str, deliver: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = socketSay)]
    fn socket_say_js(socket: &JsValue, data: &JsValue);
    #[wasm_bindgen(js_name = socketClose)]
    fn socket_close_js(socket: &JsValue);
    #[wasm_bindgen(js_name = beep)]
    fn beep_js();
    #[wasm_bindgen(js_name = tones)]
    fn tones_js(tones: &[f32]);
    #[wasm_bindgen(js_name = runScript)]
    fn run_script_js(code: &str, name: &str, echo: bool, deliver: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = stopScript)]
    fn stop_script_js(worker: &JsValue);
}

/// Runs JavaScript in a worker of its own (a task, crate::tasks):
/// `deliver(kind, text)` gets its console's lines (kind 0), then the end
/// (1) or an error (2). With `echo`, the code's value is shown as a
/// console shows it. Returns the worker, for [`stop_script`].
pub fn run_script(code: &str, name: &str, echo: bool, deliver: &JsValue) -> JsValue {
    run_script_js(code, name, echo, deliver)
}

/// Sends an HTTP request with `fetch` (crate::http_net); `headers` are a
/// JSON list of pairs. `done` gets the status, the reason, the response's
/// headers as such a list, the address that answered and the body; or
/// status 0 and what went wrong in place of the reason. Returns the call,
/// for [`http_cancel`].
#[allow(clippy::too_many_arguments)]
pub fn http_send(
    method: &str,
    url: &str,
    headers: &str,
    body: Option<Vec<u8>>,
    follow: bool,
    timeout_ms: f64,
    done: impl FnOnce(u16, String, String, String, Vec<u8>) + 'static,
) -> JsValue {
    let deliver = Closure::once_into_js(
        move |status: u16, reason: String, headers: String, url: String, body: JsValue| {
            let bytes = body
                .dyn_into::<js_sys::Uint8Array>()
                .map(|a| a.to_vec())
                .unwrap_or_default();
            done(status, reason, headers, url, bytes);
        },
    );
    http_send_js(method, url, headers, body, follow, timeout_ms, &deliver)
}

/// Gives up a request of [`http_send`].
pub fn http_cancel(call: &JsValue) {
    http_cancel_js(call);
}

/// Opens a WebSocket for the HTTP client: see `socketOpen` in web.js for
/// what `heard` gets.
pub fn socket_open(
    url: &str,
    protocols: &str,
    heard: impl Fn(u8, u16, String, Vec<u8>) + 'static,
) -> JsValue {
    let deliver = Closure::<dyn Fn(u8, u16, String, JsValue)>::new(
        move |kind: u8, code: u16, text: String, bytes: JsValue| {
            let bytes = bytes
                .dyn_into::<js_sys::Uint8Array>()
                .map(|a| a.to_vec())
                .unwrap_or_default();
            heard(kind, code, text, bytes);
        },
    );
    // JavaScript lets go of it with the socket
    socket_open_js(url, protocols, &deliver.into_js_value())
}

/// Sends a text into a WebSocket of [`socket_open`].
pub fn socket_say(socket: &JsValue, text: &str) {
    socket_say_js(socket, &JsValue::from_str(text));
}

pub fn socket_say_bytes(socket: &JsValue, bytes: &[u8]) {
    socket_say_js(socket, &js_sys::Uint8Array::from(bytes));
}

pub fn socket_close(socket: &JsValue) {
    socket_close_js(socket);
}

/// Ends a worker of [`run_script`].
pub fn stop_script(worker: &JsValue) {
    stop_script_js(worker);
}

thread_local! {
    /// Files read by the file picker, waiting to be opened on the next frame.
    static OPENED: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    /// Kept alive for the life of the page: the picker's callbacks.
    static CALLBACKS: RefCell<Vec<JsValue>> = const { RefCell::new(Vec::new()) };
    /// Unsaved work that is not in the browser's storage (yet).
    static AT_RISK: Cell<bool> = const { Cell::new(false) };
    /// The script fonts asked for (crate::script_fonts), and those that
    /// have arrived, waiting to be added on the next frame.
    static FONTS_ASKED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static FONTS_READY: RefCell<Vec<(&'static str, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    pub(super) static REPAINT: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
    /// The running app, for when the page is hidden or closed.
    static RUNNER: RefCell<Option<eframe::WebRunner>> = const { RefCell::new(None) };
}

/// Draws the app again: something it waited for has arrived.
pub(super) fn repaint() {
    REPAINT.with(|c| {
        if let Some(ctx) = c.borrow().as_ref() {
            ctx.request_repaint();
        }
    });
}

/// Hands over the app that has started.
pub fn started(runner: eframe::WebRunner) {
    RUNNER.with(|r| *r.borrow_mut() = Some(runner));
}

/// Runs `f` with the app, when a message arrives between two frames.
pub fn with_app(f: impl FnOnce(&mut App)) {
    let runner = RUNNER.with(|r| r.borrow().clone());
    if let Some(mut app) = runner.as_ref().and_then(|r| r.app_mut::<App>()) {
        f(&mut app);
    };
}

/// The page is hidden or may be closed: stores what is not stored yet.
/// Returns whether unsaved work would be lost now.
fn leaving() -> bool {
    let ctx = REPAINT.with(|c| c.borrow().clone());
    let runner = RUNNER.with(|r| r.borrow().clone());
    if let (Some(ctx), Some(runner)) = (ctx, runner) {
        if let Some(mut app) = runner.app_mut::<App>() {
            let stored = session::flush(&mut app, &ctx);
            note_risk(&app, stored);
        }
    }
    AT_RISK.with(|r| r.get())
}

/// Keeps for [`leaving`] whether unsaved work would be lost; `stored` tells
/// that the session is in the browser's storage as it is.
fn note_risk(app: &App, stored: bool) {
    let at_risk = !stored && app.tabs.iter().any(|t| t.doc.is_dirty());
    AT_RISK.with(|r| r.set(at_risk || web_fs::writing()));
}

/// Fetches the font of the script of `c` the first time a character of it
/// is drawn that no font has: it arrives in [`poll`].
fn ask_script_font(c: char) {
    let Some(file) = crate::script_fonts::file_for(c) else {
        return;
    };
    let asked = FONTS_ASKED.with(|a| {
        let mut a = a.borrow_mut();
        let new = !a.contains(&file);
        if new {
            a.push(file);
        }
        new
    });
    if !asked {
        return;
    }
    let deliver = Closure::once_into_js(move |bytes: Option<Vec<u8>>| {
        let Some(bytes) = bytes else {
            return;
        };
        FONTS_READY.with(|r| r.borrow_mut().push((file, bytes)));
        REPAINT.with(|c| {
            if let Some(ctx) = c.borrow().as_ref() {
                ctx.request_repaint();
            }
        });
    });
    fetch_font(&format!("fonts/{file}"), &deliver);
}

/// File > Open: shows the browser's file picker. The files arrive in
/// [`poll`] once they are read.
/// File > Print: the PDF of the pages opens in the browser's print dialog,
/// which lists the device's printers.
pub fn print_pdf(_name: &str, bytes: &[u8]) -> std::io::Result<()> {
    if print_pdf_js(bytes) {
        Ok(())
    } else {
        Err(std::io::Error::other("the browser blocked the new tab"))
    }
}

/// Hands `bytes` to the browser as a download named `name`.
pub fn download(name: &str, bytes: &[u8]) {
    save_file(name, bytes);
}

/// The browser answers later only: see [`pick_folder_then`].
pub fn pick_folder() -> Option<std::path::PathBuf> {
    None
}

pub fn open_dialog(app: &mut App) {
    let _ = app;
    if web_fs::in_place() {
        web_fs::pick_files();
        return;
    }
    CALLBACKS.with(|c| {
        let c = c.borrow();
        if let [deliver, done, ..] = c.as_slice() {
            pick_files(deliver, done);
        }
    });
}

/// Asks for files and hands over the name and content of each.
pub fn pick_files_for(deliver: impl Fn(String, Vec<u8>) + 'static) {
    let deliver = Closure::<dyn FnMut(String, Vec<u8>)>::new(deliver);
    let done = Closure::<dyn FnMut()>::new(|| {});
    pick_files(deliver.as_ref(), done.as_ref());
    CALLBACKS.with(|c| {
        c.borrow_mut()
            .extend([deliver.into_js_value(), done.into_js_value()])
    });
}

/// Opens the files that were dropped onto the page. A browser hands over
/// their content, not a path, and reading it takes a moment.
pub fn open_dropped(_app: &mut App, ctx: &egui::Context, files: Vec<egui::DroppedFileHandle>) {
    // folders, and files that can be saved in place
    if web_fs::take_drop() {
        return;
    }
    for file in files {
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(bytes) = file.bytes_async().await {
                let name = file.path().display().to_string();
                OPENED.with(|o| o.borrow_mut().push((name, bytes)));
                ctx.request_repaint();
            }
        });
    }
}

/// A name the browser will accept for a download.
fn clean_name(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    name.trim_matches('.').trim().to_string()
}

/// Saves a document: asks for a name when it has none or when `ask` is set,
/// then hands the file to the browser. Returns false when cancelled.
pub fn save_tab(app: &mut App, index: usize, ask: bool) -> bool {
    let tab = &mut app.tabs[index];
    // daily notes, templates and the scratchpad live in the browser's storage
    if let Some(path) = tab
        .doc
        .path
        .clone()
        .filter(|p| !ask && crate::notes::stored_in_browser(p))
    {
        let text = tab.doc.text();
        let now = crate::app::file_stamp(&path);
        let id = tab.id;
        // another tab of the browser changed it
        if let Some(held) = app.watch.held(id, &path) {
            let there = crate::notes::read_text(&path).filter(|there| *there != text);
            if let (true, Some(there)) = (now != held, there) {
                let there = Some(there.into_bytes());
                crate::overwrite::ask(app, index, path, false, now, there, false);
                return false;
            }
        }
        let tab = &mut app.tabs[index];
        return match crate::notes::store_text(&path, &text) {
            Ok(()) => {
                tab.doc.mark_saved_as(&path);
                true
            }
            Err(_) => false,
        };
    }
    if let Some(saved) = web_fs::save_tab(app, index, ask) {
        return saved;
    }
    let own = app.tabs[index].doc.path.clone();
    let name = if own.is_none() || ask {
        let suggestion = crate::save_name::suggested(app, index);
        match ask_name("Save As\n\nFile name:", &suggestion) {
            Some(name) if !clean_name(&name).is_empty() => clean_name(&name),
            _ => return false,
        }
    } else {
        app.tabs[index].name()
    };
    // encrypted when the document has a password (crate::encryption)
    let target = PathBuf::from(&name);
    let bytes = crate::csv_view::excel::saved_to(app, index, &target, |doc| doc.file_bytes());
    match bytes {
        Ok(bytes) => save_file(&name, &bytes),
        Err(e) => {
            if !crate::lossy_save::ask_again(app, index, &e) {
                app.dialogs
                    .message("Save failed", format!("Cannot save file \"{name}\".\n{e}"));
            }
            return false;
        }
    }
    // a file of a folder that can only be read stays that file
    let path = match own {
        Some(p) if !ask => p,
        _ => PathBuf::from(name),
    };
    app.tabs[index].doc.mark_saved_as(&path);
    crate::csv_view::excel::became(app, index);
    true
}

/// File > Save a Copy As.
pub fn save_copy(app: &mut App) {
    let index = app.active.min(app.tabs.len() - 1);
    if app.tabs[index].doc.lost_characters().is_some() {
        let name = PathBuf::from(crate::save_name::suggested(app, index));
        crate::lossy_save::ask(app, index, crate::lossy_save::Then::Copy(name));
        return;
    }
    let suggestion = crate::save_name::suggested(app, index);
    let tab = app.tab();
    if web_fs::in_place() {
        if let Ok(bytes) = tab.doc.file_bytes() {
            web_fs::save_copy(&suggestion, bytes);
        }
        return;
    }
    if let Some(name) = ask_name("Save a Copy As\n\nFile name:", &suggestion) {
        let name = clean_name(&name);
        if !name.is_empty() {
            let index = app.active.min(app.tabs.len() - 1);
            let target = PathBuf::from(&name);
            let bytes =
                crate::csv_view::excel::saved_to(app, index, &target, |doc| doc.file_bytes());
            match bytes {
                Ok(bytes) => save_file(&name, &bytes),
                Err(e) => app.dialogs.message("Save failed", e.to_string()),
            }
        }
    }
}

/// Saves `bytes` as a copy, asking where; `path` is the name to suggest.
pub fn write_copy(path: &std::path::Path, bytes: Vec<u8>) -> std::io::Result<()> {
    let name = path.display().to_string();
    if web_fs::in_place() {
        web_fs::save_copy(&name, bytes);
    } else if let Some(name) = ask_name("Save a Copy As\n\nFile name:", &name) {
        let name = clean_name(&name);
        if !name.is_empty() {
            save_file(&name, &bytes);
        }
    }
    Ok(())
}

/// Seconds since 1970-01-01 in the user's local time.
pub fn clock_secs() -> i64 {
    local_clock_secs() as i64
}

/// How the app was started; the web app has no command line.
#[derive(Default)]
pub struct Launch {
    pub files: Vec<PathBuf>,
    /// `-L<langCode>`: none in the browser.
    pub localization: Option<String>,
    /// None in the browser.
    pub cmdline: crate::cmdline::Options,
}

/// The web app has no windows to close.
pub fn closing(_app: &mut App, _asked: bool) -> bool {
    false
}

/// Called once when the app starts: restores the documents of the last
/// visit and wires up the browser callbacks.
pub fn startup(app: &mut App, ctx: &egui::Context, _launch: &Launch) {
    let repaint = ctx.clone();
    let deliver = Closure::<dyn FnMut(String, Vec<u8>)>::new(move |name, bytes| {
        OPENED.with(|o| o.borrow_mut().push((name, bytes)));
    });
    let done = Closure::<dyn FnMut()>::new(move || repaint.request_repaint());
    let at_risk = Closure::<dyn FnMut() -> bool>::new(leaving);
    guard_unload(at_risk.as_ref());
    CALLBACKS.with(|c| {
        *c.borrow_mut() = vec![
            deliver.into_js_value(),
            done.into_js_value(),
            at_risk.into_js_value(),
        ];
    });
    app.touch = is_touch_device();
    // Arabic, Hebrew and the Indic scripts: the browser draws a glyph at a
    // time and never joins them, so their fonts come from the site
    REPAINT.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    ctx.add_font_provider(std::sync::Arc::new(
        |request: &egui::FallbackRequest<'_>| {
            if let Some(c) = request.cluster.chars().next() {
                ask_script_font(c);
            }
            None
        },
    ));
    session::restore(app);
    web_fs::start(ctx);
}

/// Called once per frame: opens the files the picker has read and stores the
/// session when it changed.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let fonts = FONTS_READY.with(|r| std::mem::take(&mut *r.borrow_mut()));
    for (file, bytes) in fonts {
        crate::script_fonts::loaded(ctx, file, bytes);
    }
    let opened = OPENED.with(|o| std::mem::take(&mut *o.borrow_mut()));
    for (name, bytes) in opened {
        if crate::profiles::import::take_opened(app, &name, &bytes) {
            continue;
        }
        app.open_bytes(&name, &bytes);
    }
    web_fs::poll(app, ctx);
    let stored = session::autosave(app, ctx);
    note_risk(app, stored);
}

/// The alert sound: a short tone through Web Audio.
pub fn beep() {
    beep_js();
}

/// Plays `tones` (hertz and milliseconds, 0 hertz is silence) one after the
/// other. Tones that are still heard give way to new ones.
pub fn tones(tones: &[(f32, u32)]) {
    let flat: Vec<f32> = tones.iter().flat_map(|t| [t.0, t.1 as f32]).collect();
    tones_js(&flat);
}

/// Opens `url` in a new browser tab.
pub fn open_url(_ctx: &egui::Context, url: &str) -> std::io::Result<()> {
    if open_url_js(url) {
        Ok(())
    } else {
        Err(std::io::Error::other("the browser blocked the new tab"))
    }
}

/// A browser cannot hand files to other programs.
pub fn open_with_system(_target: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("not available in the web app"))
}

pub fn reveal_in_file_manager(_path: &std::path::Path) -> std::io::Result<()> {
    Err(std::io::Error::other("not available in the web app"))
}

pub fn open_terminal(_dir: &std::path::Path, _powershell: bool) -> std::io::Result<()> {
    Err(std::io::Error::other("not available in the web app"))
}

pub fn move_to_trash(_path: &std::path::Path) -> std::io::Result<()> {
    Err(std::io::Error::other("not available in the web app"))
}

thread_local! {
    /// Paste Special: the HTML or RTF content the browser handed over.
    static SPECIAL_PASTE: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
}

/// Edit > Paste Special > Paste HTML / RTF Content: asks the browser for
/// that flavour of the clipboard; [`take_special_paste`] has it once it
/// arrives.
pub fn request_special_paste(ctx: &egui::Context, html: bool) {
    let repaint = ctx.clone();
    let deliver = Closure::<dyn FnMut(JsValue)>::new(move |v: JsValue| {
        SPECIAL_PASTE.with(|p| *p.borrow_mut() = Some(v.as_string()));
        repaint.request_repaint();
    });
    let mime = if html { "text/html" } else { "text/rtf" };
    read_clipboard_type(mime, deliver.as_ref());
    CALLBACKS.with(|c| c.borrow_mut().push(deliver.into_js_value()));
}

/// Browsers have no way to keep a text out of the clipboard's history.
pub fn copy_secret(_text: &str) -> bool {
    false
}

/// NppExport's Copy to clipboard: browsers take `text/html` with the text
/// (no RTF: that goes as its source text).
pub fn copy_formats(ctx: &egui::Context, text: &str, rtf: Option<&str>, html: Option<&str>) {
    match (html, rtf) {
        (Some(h), _) if write_clipboard_html(text, &crate::bundled_plugins::html_document(h)) => {}
        (None, Some(r)) => ctx.copy_text(r.to_string()),
        _ => ctx.copy_text(text.to_string()),
    }
}

/// The clipboard's text: browsers hand it over only to a paste, so the
/// web app has none to read (View > Compare uses the last text copied in
/// NotepadEX instead).
pub fn clipboard_text() -> Option<String> {
    None
}

/// The content asked for by [`request_special_paste`]: `Some(None)` when
/// the clipboard had none.
pub fn take_special_paste() -> Option<Option<String>> {
    SPECIAL_PASTE.with(|p| p.borrow_mut().take())
}

/// Preferences > File Association: the browser has no file types.
pub fn associate(_ext: &str, _register: bool) -> Result<(), String> {
    Err("File types cannot be associated in the browser.".into())
}

/// Downloads two files (a dictionary's `.aff` and `.dic`); `done` gets
/// both, or `None` when either failed.
pub fn fetch_pair(
    first: &str,
    second: &str,
    done: impl FnOnce(Option<(Vec<u8>, Vec<u8>)>) + 'static,
) {
    let deliver = Closure::once_into_js(move |a: JsValue, b: JsValue| {
        let bytes = |v: JsValue| v.dyn_into::<js_sys::Uint8Array>().ok().map(|a| a.to_vec());
        done(bytes(a).zip(bytes(b)));
    });
    fetch_pair_js(first, second, &deliver);
}

/// Plugins > NotepadEX Plugins > Install Plugin...: asks for a .wasm file.
pub fn pick_plugin(done: impl FnOnce(String, Vec<u8>) + 'static) {
    #[wasm_bindgen(module = "/src/platform/web.js")]
    extern "C" {
        #[wasm_bindgen(js_name = pickPlugin)]
        fn pick_plugin_js(deliver: &JsValue);
    }
    pick_plugin_js(&Closure::once_into_js(done));
}
