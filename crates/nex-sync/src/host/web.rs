//! Browser host: `fetch`, `crypto.getRandomValues`, `localStorage`.

use super::{
    handle, parse_redirect, Command, Event, KeyKeeper, KEY_NAME, NEWEST_NAME, WEB_REDIRECT_URI,
};
use crate::{Client, HttpRequest, HttpResponse, Platform, Progress, SyncEngine};
use crate::{EmbeddedHost, Place, Stamp};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};

/// With the host whose user is told how far a round is.
struct Web(Option<Rc<Shared>>);

fn text(error: JsValue) -> String {
    error
        .as_string()
        .or_else(|| js_sys::Error::from(error).message().as_string())
        .unwrap_or_else(|| "request failed".into())
}

/// The response headers the engine reads. A page only sees headers the
/// server exposes to it, and Dropbox exposes these.
const HEADERS: &[&str] = &["dropbox-api-result", "retry-after", "content-type"];

/// The embedded files that arrived, by document and path, with the number of
/// their version. The browser has no folder for them: they are in memory
/// until the page closes, and come again.
type Kept = std::collections::BTreeMap<(String, String), (u64, Vec<u8>)>;

thread_local! {
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// What [`Host::embedded_folder`] begins with.
const EMBEDDED: &str = "/.notepadex-embedded/";

fn kept_key(place: Place, path: &str) -> Option<(String, String)> {
    match place {
        Place::Kept(doc) => Some((doc.to_owned(), path.to_owned())),
        Place::Beside(_) => None,
    }
}

impl EmbeddedHost for Web {
    fn stamp(&self, place: Place, path: &str) -> Result<Option<Stamp>, String> {
        let key = kept_key(place, path);
        Ok(key.and_then(|key| {
            KEPT.with_borrow(|all| {
                all.get(&key).map(|(version, bytes)| Stamp {
                    size: bytes.len() as u64,
                    modified_ns: *version,
                })
            })
        }))
    }

    fn read(&self, place: Place, path: &str) -> Result<(Stamp, Vec<u8>), String> {
        let stamp = self.stamp(place, path)?.ok_or("it is gone")?;
        let bytes = kept_key(place, path)
            .and_then(|key| KEPT.with_borrow(|all| all.get(&key).map(|f| f.1.clone())));
        Ok((stamp, bytes.unwrap_or_default()))
    }

    fn write(
        &self,
        place: Place,
        path: &str,
        bytes: &[u8],
        over: Option<Stamp>,
    ) -> Result<Stamp, String> {
        if self.stamp(place, path)? != over {
            return Err(crate::CHANGED.into());
        }
        let key = kept_key(place, path).ok_or("the browser has no folder for it")?;
        keep(key, bytes.to_vec());
        self.stamp(place, path)?.ok_or_else(|| "it is gone".into())
    }

    fn load_index(&self, _doc: &str) -> Option<String> {
        None
    }

    fn save_index(&self, _doc: &str, _text: &str) {}
}

fn keep(key: (String, String), bytes: Vec<u8>) {
    KEPT.with_borrow_mut(|all| {
        let version = all.get(&key).map_or(1, |f| f.0 + 1);
        all.insert(key, (version, bytes));
    });
}

/// The document and the path that a path in [`Host::embedded_folder`] names.
fn kept_path(path: &Path) -> Option<(String, String)> {
    let (doc, path) = path.to_str()?.strip_prefix(EMBEDDED)?.split_once('/')?;
    Some((doc.to_owned(), path.to_owned()))
}

impl Platform for Web {
    fn embedded(&self) -> Option<&dyn EmbeddedHost> {
        Some(self)
    }

    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let window = web_sys::window().ok_or("no window")?;
        let headers = web_sys::Headers::new().map_err(text)?;
        for (name, value) in &request.headers {
            headers.set(name, value).map_err(text)?;
        }
        let init = web_sys::RequestInit::new();
        init.set_method(request.method);
        init.set_headers(&headers);
        init.set_cache(web_sys::RequestCache::NoStore);
        if !request.body.is_empty() {
            init.set_body(&js_sys::Uint8Array::from(&request.body[..]));
        }
        let call = web_sys::Request::new_with_str_and_init(&request.url, &init).map_err(text)?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_request(&call))
            .await
            .map_err(text)?
            .dyn_into()
            .map_err(text)?;
        let headers = HEADERS
            .iter()
            .filter_map(|name| {
                let value = response.headers().get(name).ok()??;
                Some((name.to_string(), value))
            })
            .collect();
        let buffer = JsFuture::from(response.array_buffer().map_err(text)?)
            .await
            .map_err(text)?;
        Ok(HttpResponse {
            status: response.status(),
            headers,
            body: js_sys::Uint8Array::new(&buffer).to_vec(),
        })
    }

    fn progress(&self, progress: Progress) {
        if let Some(shared) = &self.0 {
            let event = Event::Progress(progress);
            shared.outbox.borrow_mut().push_back(event);
            (shared.wake)();
        }
    }

    fn random_bytes(&self, buf: &mut [u8]) {
        random_bytes(buf);
    }

    fn now_ms(&self) -> u64 {
        js_sys::Date::now() as u64
    }

    fn store_newest(&self, text: &str) {
        Host::save(NEWEST_NAME, text);
    }

    fn load_newest(&self) -> Option<String> {
        Host::load(NEWEST_NAME)
    }

    fn drop_newest(&self) {
        Host::remove(NEWEST_NAME);
    }
}

fn random_bytes(buf: &mut [u8]) {
    web_sys::window()
        .and_then(|w| w.crypto().ok())
        .and_then(|c| c.get_random_values_with_u8_array(buf).ok())
        .expect("the browser provides randomness");
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// Where the application keeps the link and the key of the encryption, by
/// the names of [`Host::load`]. The browser has no place of its own for
/// secrets, and encrypts only asynchronously.
#[derive(Clone, Copy)]
pub struct Vault {
    pub read: fn(&str) -> Option<String>,
    pub write: fn(&str, &str),
    pub delete: fn(&str),
    /// Resolves once all that was written is stored.
    pub stored: fn() -> js_sys::Promise,
}

/// The name of the link to the account.
const LINK_NAME: &str = "sync";

struct Shared {
    vault: Vault,
    engine: RefCell<Option<SyncEngine>>,
    keeper: RefCell<KeyKeeper>,
    inbox: RefCell<Vec<Command>>,
    outbox: RefCell<VecDeque<Event>>,
    running: Cell<bool>,
    /// A task waits for changes in the cloud ([`watch`]).
    watching: Cell<bool>,
    wake: Box<dyn Fn()>,
}

async fn sleep(seconds: u64) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                &resolve,
                (seconds * 1000) as i32,
            );
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// Waits for the service to say that something changed, once: after a
/// change the next batch of commands starts it again.
fn watch(shared: &Rc<Shared>) {
    let request = |shared: &Shared| {
        let engine = shared.engine.borrow();
        // While a round runs, the engine is away: look again later.
        engine.as_ref().map(SyncEngine::watch_request)
    };
    let Some(Some(mut current)) = request(shared) else {
        return;
    };
    if shared.watching.replace(true) {
        return;
    }
    let shared = shared.clone();
    spawn_local(async move {
        loop {
            let answer = match Web(None).http(current.clone()).await {
                Ok(response) => SyncEngine::parse_watch(&response),
                Err(_) => crate::Watched {
                    changed: false,
                    wait: 30,
                },
            };
            if answer.pause() > 0 {
                sleep(answer.pause()).await;
            }
            match request(&shared) {
                Some(Some(next)) => current = next,
                // Unlinked.
                Some(None) => break,
                None => {}
            }
            if answer.changed {
                shared.outbox.borrow_mut().push_back(Event::Changed);
                break;
            }
        }
        shared.watching.set(false);
        (shared.wake)();
    });
}

pub struct Host {
    shared: Rc<Shared>,
}

impl Host {
    /// `wake` is called when events are waiting. If the page was loaded by
    /// the redirect that ends an authorization, the link is completed and
    /// the code disappears from the address bar.
    pub fn new(app_key: &str, vault: Vault, wake: impl Fn() + 'static) -> Host {
        Self::with_client(Client::dropbox(app_key), vault, wake)
    }

    /// A host for any service; `wake` as in [`new`](Self::new).
    pub fn with_client(client: Client, vault: Vault, wake: impl Fn() + 'static) -> Host {
        let mut engine = SyncEngine::with_client(client, (vault.read)(LINK_NAME).as_deref());
        let mut keeper = KeyKeeper::default();
        keeper.start(&mut engine, (vault.read)(KEY_NAME));
        let host = Host {
            shared: Rc::new(Shared {
                vault,
                engine: RefCell::new(Some(engine)),
                keeper: RefCell::new(keeper),
                inbox: RefCell::new(Vec::new()),
                outbox: RefCell::new(VecDeque::new()),
                running: Cell::new(false),
                watching: Cell::new(false),
                wake: Box::new(wake),
            }),
        };
        if let Some(window) = web_sys::window() {
            let location = window.location();
            let query = location.search().unwrap_or_default();
            let authorizing = host
                .shared
                .engine
                .borrow()
                .as_ref()
                .is_some_and(SyncEngine::is_authorizing);
            if authorizing && (query.contains("code=") || query.contains("error=")) {
                host.send(match parse_redirect(&query) {
                    Some((code, state)) => Command::FinishLink {
                        code,
                        state: Some(state.unwrap_or_default()),
                    },
                    None => Command::CancelLink,
                });
                if let (Ok(history), Ok(path)) = (window.history(), location.pathname()) {
                    let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
                }
            }
        }
        host
    }

    pub fn send(&self, command: Command) {
        self.shared.inbox.borrow_mut().push(command);
        if self.shared.running.replace(true) {
            return;
        }
        let shared = self.shared.clone();
        spawn_local(async move {
            let web = Web(Some(shared.clone()));
            loop {
                let batch = std::mem::take(&mut *shared.inbox.borrow_mut());
                if batch.is_empty() {
                    break;
                }
                // The task owns the engine while it works: nothing else
                // touches it, commands wait in the inbox.
                let Some(mut engine) = shared.engine.borrow_mut().take() else {
                    break;
                };
                let mut keeper = shared.keeper.take();
                keeper.before(&mut engine, &web, || (shared.vault.read)(KEY_NAME));
                let (events, state) = handle(&mut engine, &web, batch).await;
                if let Some(key) = keeper.after(&engine) {
                    match key {
                        Some(key) => (shared.vault.write)(KEY_NAME, &key),
                        None => (shared.vault.delete)(KEY_NAME),
                    }
                }
                shared.keeper.replace(keeper);
                *shared.engine.borrow_mut() = Some(engine);
                if let Some(state) = state {
                    (shared.vault.write)(LINK_NAME, &state);
                }
                if events.iter().any(|e| matches!(e, Event::Linked)) {
                    shared.inbox.borrow_mut().insert(0, Command::Sync);
                }
                shared.outbox.borrow_mut().extend(events);
                (shared.wake)();
                watch(&shared);
            }
            shared.running.set(false);
        });
    }

    pub fn poll(&self) -> Vec<Event> {
        self.shared.outbox.borrow_mut().drain(..).collect()
    }

    /// Starts linking; true because the browser comes back by itself.
    pub fn begin_link(&self) -> bool {
        self.send(Command::BeginLink {
            redirect_uri: Some(WEB_REDIRECT_URI.to_owned()),
        });
        true
    }

    /// True: the page itself goes to the service and is loaded again when the
    /// user comes back. It leaves once the begun link is stored, which the
    /// next page needs.
    pub fn open_url(&self, url: &str) -> bool {
        let Some(window) = web_sys::window() else {
            return false;
        };
        let (stored, url) = (self.shared.vault.stored, url.to_string());
        spawn_local(async move {
            let _ = JsFuture::from(stored()).await;
            let _ = window.location().assign(&url);
        });
        true
    }

    /// Where the embedded files of a synced document seem to be: see
    /// [`embedded_file`](Self::embedded_file).
    pub fn embedded_folder(doc: &str) -> Option<PathBuf> {
        Some(format!("{EMBEDDED}{doc}").into())
    }

    /// The embedded file at a path in [`embedded_folder`]; `None`: the path
    /// is elsewhere, `Some(None)`: it has not arrived.
    ///
    /// [`embedded_folder`]: Self::embedded_folder
    pub fn embedded_file(path: &Path) -> Option<Option<Vec<u8>>> {
        let key = kept_path(path)?;
        Some(KEPT.with_borrow(|all| all.get(&key).map(|f| f.1.clone())))
    }

    /// Changes one of them; false: the path is elsewhere.
    pub fn write_embedded(path: &Path, bytes: &[u8]) -> bool {
        let key = kept_path(path);
        let is_one = key.is_some();
        if let Some(key) = key {
            keep(key, bytes.to_vec());
        }
        is_one
    }

    pub fn new_id() -> String {
        let mut bytes = [0u8; 8];
        random_bytes(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn load(name: &str) -> Option<String> {
        storage()?.get_item(&format!("notepadex.{name}.v1")).ok()?
    }

    pub fn save(name: &str, value: &str) {
        if let Some(storage) = storage() {
            let _ = storage.set_item(&format!("notepadex.{name}.v1"), value);
        }
    }

    fn remove(name: &str) {
        if let Some(storage) = storage() {
            let _ = storage.remove_item(&format!("notepadex.{name}.v1"));
        }
    }
}
