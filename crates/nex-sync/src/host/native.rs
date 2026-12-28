//! Desktop host: a worker thread, blocking HTTP, a file for the link.

use super::disk::EMBEDDED;
use super::{
    handle, parse_redirect, Command, DiskFolders, Event, KeyKeeper, DESKTOP_REDIRECT_PORT,
    DESKTOP_REDIRECT_URI, KEY_NAME, NEWEST_NAME,
};
use crate::{Client, HttpRequest, HttpResponse, Platform, Progress, Step, SyncEngine};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Native {
    agent: ureq::Agent,
    folders: Option<DiskFolders>,
    /// Tells the user how far a round is.
    tell: Option<Box<dyn Fn(Progress)>>,
}

/// So many files are downloaded at the same time.
const AT_ONCE: usize = 8;

impl Platform for Native {
    fn folders(&self) -> Option<&dyn crate::FolderHost> {
        self.folders.as_ref().map(|f| f as _)
    }

    fn embedded(&self) -> Option<&dyn crate::EmbeddedHost> {
        self.folders.as_ref().map(|f| f as _)
    }

    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        send(&self.agent, request)
    }

    fn at_once(&self) -> usize {
        AT_ONCE
    }

    async fn http_all(&self, requests: Vec<HttpRequest>) -> Vec<Result<HttpResponse, String>> {
        let answers: Vec<OnceLock<_>> = requests.iter().map(|_| OnceLock::new()).collect();
        let (next, agent) = (AtomicUsize::new(0), &self.agent);
        let work = || {
            while let Some(at) = Some(next.fetch_add(1, Relaxed)).filter(|n| *n < requests.len()) {
                let _ = answers[at].set(send(agent, requests[at].clone()));
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..requests.len().min(AT_ONCE) {
                // (Without another thread, this one does it all.)
                let _ = std::thread::Builder::new().spawn_scoped(scope, work);
            }
            work();
        });
        let answer = |a: OnceLock<_>| a.into_inner().unwrap_or(Err("not sent".into()));
        answers.into_iter().map(answer).collect()
    }

    fn progress(&self, progress: Progress) {
        if let Some(tell) = &self.tell {
            tell(progress);
        }
    }

    fn random_bytes(&self, buf: &mut [u8]) {
        random_bytes(buf);
    }

    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn store_base(&self, id: &str, bytes: &[u8]) {
        let (Some(dir), Some(path)) = (base_dir(), base_path(id)) else {
            return;
        };
        if std::fs::create_dir_all(&dir).is_ok() {
            write_file(&path, bytes);
        }
    }

    fn load_base(&self, id: &str) -> Option<Vec<u8>> {
        std::fs::read(base_path(id)?).ok()
    }

    fn drop_base(&self, id: Option<&str>) {
        match id {
            Some(id) => {
                if let Some(path) = base_path(id) {
                    let _ = std::fs::remove_file(path);
                }
            }
            None => {
                if let Some(dir) = base_dir() {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
        }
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

fn send(agent: &ureq::Agent, request: HttpRequest) -> Result<HttpResponse, String> {
    // Development hook: talk to `examples/fake_dropbox` instead.
    #[cfg(debug_assertions)]
    let request = match std::env::var("NOTEPADEX_DROPBOX_TEST_SERVER") {
        Ok(server) => HttpRequest {
            url: request
                .url
                .replace("https://api.dropboxapi.com", &server)
                .replace("https://notify.dropboxapi.com", &server)
                .replace("https://content.dropboxapi.com", &server),
            ..request
        },
        Err(_) => request,
    };
    let mut call = agent.request(request.method, &request.url);
    for (name, value) in &request.headers {
        call = call.set(name, value);
    }
    let response = match call.send_bytes(&request.body) {
        Ok(response) | Err(ureq::Error::Status(_, response)) => response,
        Err(e) => return Err(e.to_string()),
    };
    let status = response.status();
    let headers = response
        .headers_names()
        .into_iter()
        .filter_map(|name| {
            let value = response.header(&name)?.to_owned();
            Some((name, value))
        })
        .collect();
    let mut body = Vec::new();
    response
        .into_reader()
        .take(crate::MAX_DOC_BYTES as u64 + 1024)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

/// Where the documents are kept as the cloud last had them.
fn base_dir() -> Option<PathBuf> {
    Some(config_dir()?.join("sync-base"))
}

/// Ids come from the cloud too: only what looks like one names a file.
fn base_path(id: &str) -> Option<PathBuf> {
    let valid = (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric());
    if valid {
        Some(base_dir()?.join(id))
    } else {
        None
    }
}

/// Copies of documents nobody closed here (their window never came back)
/// go after three months.
fn sweep_bases() {
    sweep(base_dir());
    // The embedded files too. (One that is still needed comes again.)
    sweep(config_dir().map(|d| d.join(EMBEDDED)));
}

fn sweep(dir: Option<PathBuf>) {
    const KEEP: Duration = Duration::from_secs(90 * 24 * 3600);
    let entries = dir.and_then(|d| std::fs::read_dir(d).ok());
    for entry in entries.into_iter().flatten().flatten() {
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > KEEP) {
            let path = entry.path();
            let _ = match entry.file_type().is_ok_and(|t| t.is_dir()) {
                true => std::fs::remove_dir_all(path),
                false => std::fs::remove_file(path),
            };
        }
    }
}

fn random_bytes(buf: &mut [u8]) {
    getrandom::fill(buf).expect("the operating system provides randomness");
}

/// `%APPDATA%\NotepadEX`, `~/Library/Application Support/NotepadEX` or
/// `$XDG_CONFIG_HOME/notepadex`; `NOTEPADEX_CONFIG_DIR` (`-settingsDir`)
/// replaces it.
fn config_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = var("NOTEPADEX_CONFIG_DIR") {
        return Some(dir);
    }
    if cfg!(windows) {
        Some(var("APPDATA")?.join("NotepadEX"))
    } else if cfg!(target_os = "macos") {
        Some(var("HOME")?.join("Library/Application Support/NotepadEX"))
    } else {
        let base = var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?;
        Some(base.join("notepadex"))
    }
}

/// The system's credential store, which the application hands to the
/// host: each secret has an account name. The calls may ask the user
/// something and take long; they run on the worker thread.
#[derive(Clone, Copy)]
pub struct Vault {
    pub read: fn(&str) -> Option<String>,
    /// Fails when the secret was not kept.
    pub write: fn(&str, &str) -> Result<(), String>,
    pub delete: fn(&str),
}

/// The link is there, and its token does not come.
const LOCKED: &str = "The system's credential store did not give the sign-in back. Unlock it and \
                      restart NotepadEX, or link again.";

/// Reads and writes `sync.json`, with the token of the link in the
/// [`Vault`] instead of the file. A token goes to the file first, which only
/// the user can read, and from there to the vault, on a thread of its own:
/// a vault that asks the user something, or never answers, holds up neither
/// the sign-in nor the sync. Without a vault, or when it refuses the token,
/// the token stays in the file.
struct LinkFile {
    vault: Option<Vault>,
    /// Names the secret; in the file, so that every settings folder has a
    /// link of its own.
    id: Option<String>,
    /// The token as the vault has it.
    stored: Option<String>,
    /// A token on its way to the vault, and whether it got there.
    moving: Option<(String, Receiver<bool>)>,
    /// Refused once: not asked again in this run.
    refused: bool,
}

impl LinkFile {
    fn new(vault: Option<Vault>) -> LinkFile {
        LinkFile {
            vault,
            id: None,
            stored: None,
            moving: None,
            refused: false,
        }
    }

    fn account(id: &str) -> String {
        format!("cloud-sync-{id}")
    }

    /// Whether the token of this file is in the vault.
    fn in_vault(&self, text: &str) -> bool {
        let value = serde_json::from_str::<Value>(text).unwrap_or_default();
        self.vault.is_some()
            && value["tokens"]["refresh_token"] == ""
            && value["vault"].as_str().is_some_and(|id| !id.is_empty())
    }

    /// The state for the engine, from the text of the file.
    fn unpack(&mut self, text: &str) -> Option<String> {
        let mut value: Value = serde_json::from_str(text).ok()?;
        self.id = value["vault"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        if let (Some(id), true) = (&self.id, value["tokens"]["refresh_token"] == "") {
            let token = self
                .vault
                .as_ref()
                .and_then(|v| (v.read)(&Self::account(id)));
            match token {
                Some(token) => {
                    value["tokens"]["refresh_token"] = token.clone().into();
                    self.stored = Some(token);
                }
                // The store is locked or lost it: not linked in this run.
                None => value["tokens"] = Value::Null,
            }
        }
        Some(value.to_string())
    }

    fn token(state: &str) -> Option<String> {
        let value: Value = serde_json::from_str(state).ok()?;
        value["tokens"]["refresh_token"].as_str().map(str::to_owned)
    }

    /// The text for the file, from the engine's state. This does not wait
    /// for the vault.
    fn pack(&self, state: &str) -> String {
        let token = Self::token(state);
        let (Some(id), true) = (&self.id, token.is_some() && token == self.stored) else {
            return state.to_owned();
        };
        let Ok(mut value) = serde_json::from_str::<Value>(state) else {
            return state.to_owned();
        };
        // The access token is good for a few hours: the next start gets a
        // new one.
        value["tokens"]["refresh_token"] = "".into();
        value["tokens"]["access_token"] = "".into();
        value["tokens"]["expires_at_ms"] = 0.into();
        value["vault"] = id.clone().into();
        value.to_string()
    }

    /// Brings the vault to the engine's state, without waiting for it. True
    /// when a token got there: the file is to be written without it.
    fn settle(&mut self, state: &str) -> bool {
        let Some(vault) = self.vault else {
            return false;
        };
        let mut arrived = false;
        if let Some((token, answer)) = self.moving.take() {
            match answer.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.moving = Some((token, answer));
                    return false;
                }
                Ok(true) => {
                    self.stored = Some(token);
                    arrived = true;
                }
                _ => self.refused = true,
            }
        }
        let token = Self::token(state);
        if token == self.stored {
            return arrived;
        }
        match token {
            Some(token) if !self.refused => {
                self.stored = None;
                let id = self.id.get_or_insert_with(Host::new_id);
                let (account, secret) = (Self::account(id), token.clone());
                let (done, answer) = channel();
                let write = move || {
                    let _ = done.send((vault.write)(&account, &secret).is_ok());
                };
                // (Should there be no thread, the answer is a refusal.)
                let _ = std::thread::Builder::new()
                    .name("cloud-credentials".into())
                    .spawn(write);
                self.moving = Some((token, answer));
            }
            Some(_) => {}
            // Unlinked.
            None => {
                self.stored = None;
                if let Some(account) = self.id.as_deref().map(Self::account) {
                    let _ = std::thread::Builder::new()
                        .name("cloud-credentials".into())
                        .spawn(move || (vault.delete)(&account));
                }
                // One of the next link has another name: the vault may take
                // this away late.
                self.id = None;
            }
        }
        false
    }
}

/// Reads and writes `sync-key.json`, the key of the end-to-end encryption
/// ([`SyncEngine::key_json`]), with the key itself in the [`Vault`] where
/// there is one, as [`LinkFile`] does with the token.
struct KeyStore {
    vault: Option<Vault>,
    /// The file as it was last read, and what came of it: the vault is not
    /// asked twice about the same.
    read: Option<(String, Option<String>)>,
}

impl KeyStore {
    fn account(id: &str) -> String {
        format!("cloud-sync-key-{id}")
    }

    fn load(&mut self) -> Option<String> {
        let text = Host::load(KEY_NAME)?;
        if let Some((_, key)) = self.read.as_ref().filter(|(read, _)| *read == text) {
            return key.clone();
        }
        let key = self.unpack(&text);
        self.read = Some((text, key.clone()));
        key
    }

    fn unpack(&self, text: &str) -> Option<String> {
        let mut value: Value = serde_json::from_str(text).ok()?;
        if let Some(id) = value["vault"].as_str().map(str::to_owned) {
            value["key"] = (self.vault?.read)(&Self::account(&id))?.into();
            value.as_object_mut()?.remove("vault");
        }
        Some(value.to_string())
    }

    /// `None`: there is no key any more.
    fn save(&mut self, key: Option<&str>) {
        self.read = None;
        let old = Host::load(KEY_NAME)
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value["vault"].as_str().map(str::to_owned));
        let Some(key) = key else {
            Host::remove(KEY_NAME);
            if let (Some(vault), Some(id)) = (&self.vault, old) {
                (vault.delete)(&Self::account(&id));
            }
            return;
        };
        let text = self
            .vault
            .and_then(|vault| {
                let mut value: Value = serde_json::from_str(key).ok()?;
                let secret = value["key"].as_str()?.to_owned();
                let id = old.unwrap_or_else(Host::new_id);
                let account = Self::account(&id);
                (vault.write)(&account, &secret).ok()?;
                // Without this key the cloud cannot be read: be sure that
                // the vault gives it back.
                if (vault.read)(&account)? != secret {
                    return None;
                }
                value["key"] = "".into();
                value["vault"] = id.into();
                Some(value.to_string())
            })
            .unwrap_or_else(|| key.to_owned());
        Host::save(KEY_NAME, &text);
    }
}

/// Waits for the service to say that something changed, on a thread of
/// its own: the answer takes up to two and a half minutes. After a change
/// it rests until the next request, which the worker sends after each
/// batch of commands.
fn watch(requests: Receiver<Option<HttpRequest>>, changed: impl Fn() -> bool) {
    let platform = Native {
        agent: ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout(Duration::from_secs(180))
            .user_agent("NotepadEX")
            .try_proxy_from_env(true)
            .build(),
        folders: None,
        tell: None,
    };
    let mut current: Option<HttpRequest> = None;
    loop {
        if current.is_none() {
            match requests.recv() {
                Ok(request) => current = request,
                Err(_) => return,
            }
        }
        if let Some(request) = requests.try_iter().last() {
            current = request;
        }
        let Some(request) = current.clone() else {
            continue;
        };
        let answer = match pollster::block_on(platform.http(request)) {
            Ok(response) => SyncEngine::parse_watch(&response),
            Err(_) => crate::Watched {
                changed: false,
                wait: 30,
            },
        };
        if let Some(request) = requests.try_iter().last() {
            current = request;
        }
        if answer.changed && current.take().is_some() && !changed() {
            return;
        }
        let until = Instant::now() + Duration::from_secs(answer.pause());
        loop {
            match requests.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(request) => current = request,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

pub struct Host {
    commands: Sender<Command>,
    events: Receiver<Event>,
    /// Ends the listener of the last [`begin_link`](Self::begin_link).
    listening: Mutex<Arc<AtomicBool>>,
}

impl Host {
    /// `wake` is called, from the worker thread, when events are waiting.
    pub fn new(app_key: &str, wake: impl Fn() + Send + Sync + 'static) -> Host {
        Self::with_client(Client::dropbox(app_key), None, wake)
    }

    /// A host for any service, which keeps the token of the link in
    /// `vault`; `wake` as in [`new`](Self::new).
    pub fn with_client(
        client: Client,
        vault: Option<Vault>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Host {
        let (commands, inbox) = channel::<Command>();
        let (outbox, events) = channel();
        let wake = Arc::new(wake);
        let (watched, requests) = channel();
        {
            let (outbox, wake) = (outbox.clone(), wake.clone());
            let _ = std::thread::Builder::new()
                .name("cloud-watch".into())
                .spawn(move || {
                    watch(requests, || {
                        let sent = outbox.send(Event::Changed).is_ok();
                        wake();
                        sent
                    })
                });
        }
        std::thread::Builder::new()
            .name("cloud-sync".into())
            .spawn(move || {
                let tell = {
                    let (outbox, wake) = (outbox.clone(), wake.clone());
                    move |progress| {
                        let _ = outbox.send(Event::Progress(progress));
                        wake();
                    }
                };
                let platform = Native {
                    agent: ureq::AgentBuilder::new()
                        .timeout_connect(Duration::from_secs(15))
                        // (Not for a whole request: a large file takes long.)
                        .timeout_read(Duration::from_secs(120))
                        .timeout_write(Duration::from_secs(120))
                        .max_idle_connections_per_host(AT_ONCE)
                        .user_agent("NotepadEX")
                        .try_proxy_from_env(true)
                        .build(),
                    folders: config_dir().map(DiskFolders::new),
                    tell: Some(Box::new(tell)),
                };
                let mut key_store = KeyStore { vault, read: None };
                let mut file = LinkFile::new(vault);
                let saved = Self::load("sync");
                let in_vault = saved.as_deref().is_some_and(|text| file.in_vault(text));
                if in_vault {
                    platform.progress(Progress::new(Step::Credentials, 0, 0));
                }
                let saved = saved.and_then(|text| file.unpack(&text));
                if in_vault && file.stored.is_none() {
                    let _ = outbox.send(Event::LinkFailed(LOCKED.into()));
                }
                let mut engine = SyncEngine::with_client(client, saved.as_deref());
                let mut keeper = KeyKeeper::default();
                keeper.start(&mut engine, key_store.load());
                sweep_bases();
                let mut follows = None;
                while let Some(first) = follows.take().or_else(|| inbox.recv().ok()) {
                    // Everything that queued up meanwhile is one batch.
                    let mut batch = vec![first];
                    batch.extend(inbox.try_iter());
                    keeper.before(&mut engine, &platform, || key_store.load());
                    let (events, state) = pollster::block_on(handle(&mut engine, &platform, batch));
                    if let Some(key) = keeper.after(&engine) {
                        key_store.save(key.as_deref());
                    }
                    if let Some(state) = state {
                        Self::save("sync", &file.pack(&state));
                    }
                    let _ = watched.send(engine.watch_request());
                    if events.iter().any(|e| matches!(e, Event::Linked)) {
                        follows = Some(Command::Sync);
                    }
                    for event in events {
                        if outbox.send(event).is_err() {
                            return;
                        }
                    }
                    wake();
                    // A new token, or one that a link of an older version
                    // has in the file.
                    let state = engine.state_json();
                    if file.settle(&state) {
                        Self::save("sync", &file.pack(&state));
                    }
                }
            })
            .expect("a thread can be started");
        Host {
            commands,
            events,
            listening: Mutex::default(),
        }
    }

    pub fn send(&self, command: Command) {
        if matches!(command, Command::CancelLink) {
            self.stop_listening();
        }
        let _ = self.commands.send(command);
    }

    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Waits for events, for the last sync before the application quits.
    pub fn wait(&self, timeout: Duration) -> Vec<Event> {
        self.events.recv_timeout(timeout).into_iter().collect()
    }

    /// Ends the listener of an earlier link, which would keep the port and
    /// later cancel the link that follows.
    fn stop_listening(&self) -> Arc<AtomicBool> {
        let mut listening = self.listening.lock().unwrap_or_else(|e| e.into_inner());
        listening.store(true, Relaxed);
        *listening = Arc::default();
        listening.clone()
    }

    /// Starts linking. The service sends the browser back to a listener on
    /// this machine; when the port is taken, Dropbox shows the code
    /// instead and the user pastes it ([`Command::FinishLink`]). (The other
    /// services cannot: the link fails with [`Event::LinkFailed`].)
    ///
    /// Returns whether the browser comes back by itself (true) or the user
    /// has to paste the code (false).
    pub fn begin_link(&self) -> bool {
        let stop = self.stop_listening();
        let bind = || TcpListener::bind(("127.0.0.1", DESKTOP_REDIRECT_PORT));
        let mut bound = bind();
        // The earlier listener lets go of the port in a moment.
        for _ in 0..10 {
            if bound.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
            bound = bind();
        }
        let redirect_uri = match bound {
            Ok(listener) => {
                let commands = self.commands.clone();
                let _ = std::thread::Builder::new()
                    .name("cloud-link".into())
                    .spawn(move || listen(listener, commands, &stop));
                Some(DESKTOP_REDIRECT_URI.to_owned())
            }
            Err(_) => None,
        };
        let redirected = redirect_uri.is_some();
        self.send(Command::BeginLink { redirect_uri });
        redirected
    }

    /// False: the page opens in the user's browser, next to the application.
    pub fn open_url(&self, _url: &str) -> bool {
        false
    }

    /// The synced folders' versions, to look at.
    pub fn folders() -> Option<DiskFolders> {
        config_dir().map(DiskFolders::new)
    }

    /// Where the embedded files of a synced document without a file here are.
    pub fn embedded_folder(doc: &str) -> Option<PathBuf> {
        Self::folders()?.kept_folder(doc)
    }

    pub fn new_id() -> String {
        let mut bytes = [0u8; 8];
        random_bytes(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Small values the host keeps between runs, by name.
    pub fn load(name: &str) -> Option<String> {
        std::fs::read_to_string(config_dir()?.join(format!("{name}.json"))).ok()
    }

    pub fn save(name: &str, value: &str) {
        let Some(dir) = config_dir() else { return };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        write_file(&dir.join(format!("{name}.json")), value.as_bytes());
    }

    fn remove(name: &str) {
        if let Some(dir) = config_dir() {
            let _ = std::fs::remove_file(dir.join(format!("{name}.json")));
        }
    }
}

/// Replaces a file in one step.
pub(super) fn write_file(path: &Path, value: &[u8]) {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = write_private(&tmp, value).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The link to the account and the documents: readable by the user only.
fn write_private(path: &Path, value: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(value)
}

/// Serves the redirect of one authorization, for five minutes at most.
fn listen(listener: TcpListener, commands: Sender<Command>, stop: &AtomicBool) {
    let _ = listener.set_nonblocking(true);
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        if stop.load(Relaxed) {
            return;
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let _ = stream.set_nonblocking(false);
        // Browsers open connections ahead and say nothing on them, while the
        // one with the answer waits.
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let mut line = String::new();
        if BufReader::new(&stream)
            .take(8192)
            .read_line(&mut line)
            .is_err()
        {
            continue;
        }
        // "GET /?code=...&state=... HTTP/1.1"
        let target = line.split_whitespace().nth(1).unwrap_or_default();
        let Some((path, query)) = target.split_once('?') else {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        };
        let result = (path == "/").then(|| parse_redirect(query)).flatten();
        let text = if result.is_some() {
            "NotepadEX got your approval. You can close this page."
        } else {
            "NotepadEX was not linked. You can close this page and try again."
        };
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>NotepadEX</title>\
             <body style=\"font:16px system-ui;margin:4em auto;max-width:30em\">{text}"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = commands.send(match result {
            Some((code, state)) => Command::FinishLink {
                code,
                // A redirect without state is refused by the engine.
                state: Some(state.unwrap_or_default()),
            },
            None => Command::CancelLink,
        });
        return;
    }
    let _ = commands.send(Command::CancelLink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static SECRETS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    fn vault() -> Vault {
        Vault {
            read: |account| {
                let secrets = SECRETS.lock().unwrap();
                let found = secrets.iter().find(|(a, _)| a == account)?;
                Some(found.1.clone())
            },
            write: |account, secret| {
                if secret.len() > 100 {
                    return Err("too long".into());
                }
                let mut secrets = SECRETS.lock().unwrap();
                secrets.retain(|(a, _)| a != account);
                secrets.push((account.into(), secret.into()));
                Ok(())
            },
            delete: |account| SECRETS.lock().unwrap().retain(|(a, _)| a != account),
        }
    }

    #[test]
    fn the_token_is_in_the_vault_and_not_in_the_file() {
        let state = |access: &str, refresh: &str| {
            format!(
                r#"{{"provider":"dropbox","tokens":{{"access_token":"{access}","expires_at_ms":9,"refresh_token":"{refresh}","account_id":"me"}},"pending_auth":null}}"#
            )
        };
        let json = |text: &str| serde_json::from_str::<Value>(text).unwrap();

        // The vault answers on another thread.
        let settled = |file: &mut LinkFile, state: &str| {
            for _ in 0..500 {
                if file.settle(state) {
                    break;
                }
                if file.moving.is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            file.pack(state)
        };

        // A file of an older version: its token moves, and is in the file
        // until it has.
        let old = state("ACCESS", "REFRESH");
        let mut file = LinkFile::new(Some(vault()));
        assert!(!file.in_vault(&old));
        let loaded = file.unpack(&old).unwrap();
        assert_eq!(json(&loaded), json(&old));
        assert_eq!(json(&file.pack(&loaded)), json(&old));
        let text = settled(&mut file, &loaded);
        assert!(
            !text.contains("REFRESH") && !text.contains("ACCESS"),
            "{text}"
        );
        assert!(!file.settle(&loaded) && file.moving.is_none());

        // The next start has it again, and the engine takes it for a link.
        let mut file = LinkFile::new(Some(vault()));
        assert!(file.in_vault(&text));
        let loaded = file.unpack(&text).unwrap();
        assert_eq!(json(&loaded)["tokens"]["refresh_token"], "REFRESH");
        assert!(SyncEngine::new("app-key", Some(&loaded)).is_linked());
        assert!(!file.settle(&loaded) && file.moving.is_none());

        // A new token replaces the old one under the same name.
        let text = settled(&mut file, &state("A2", "REFRESH2"));
        let loaded = LinkFile::new(Some(vault())).unpack(&text).unwrap();
        assert_eq!(json(&loaded)["tokens"]["refresh_token"], "REFRESH2");

        // One the vault refuses stays in the file.
        let long = state("A3", &"x".repeat(200));
        let text = settled(&mut file, &long);
        assert!(file.refused);
        assert_eq!(json(&text), json(&long));

        // Unlinked: gone from the vault.
        SECRETS.lock().unwrap().clear();
        let mut file = LinkFile::new(Some(vault()));
        let text = settled(&mut file, &state("A", "SECOND"));
        file.settle(r#"{"provider":"dropbox","tokens":null,"pending_auth":null}"#);
        for _ in 0..500 {
            if SECRETS.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(SECRETS.lock().unwrap().is_empty());
        // What the vault lost is no link.
        let loaded = LinkFile::new(Some(vault())).unpack(&text).unwrap();
        assert!(!SyncEngine::new("app-key", Some(&loaded)).is_linked());

        // One that never answers holds up nothing.
        let mut file = LinkFile::new(Some(Vault {
            write: |_, _| loop {
                std::thread::park();
            },
            ..vault()
        }));
        let began = Instant::now();
        assert!(!file.settle(&old) && !file.settle(&old));
        assert_eq!(json(&file.pack(&old)), json(&old));
        assert!(began.elapsed() < Duration::from_secs(1));

        // Without a vault nothing changes.
        let mut file = LinkFile::new(None);
        assert!(!file.settle(&old));
        assert_eq!(file.pack(&old), old);
    }

    #[test]
    fn only_ids_name_files() {
        assert!(base_path("../x").is_none());
        assert!(base_path("").is_none());
        assert!(base_path("a.b").is_none());
    }

    /// Talks to the real Dropbox: `cargo test -p nex-sync --features host -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn dropbox_refuses_a_made_up_token() {
        let platform = Native {
            agent: ureq::AgentBuilder::new().try_proxy_from_env(true).build(),
            folders: None,
            tell: None,
        };
        let response = pollster::block_on(platform.http(HttpRequest {
            method: "POST",
            url: "https://api.dropboxapi.com/2/files/list_folder".into(),
            headers: vec![
                ("Authorization".into(), "Bearer made-up".into()),
                ("Content-Type".into(), "application/json".into()),
            ],
            body: br#"{"path":""}"#.to_vec(),
        }))
        .unwrap();
        assert!(matches!(response.status, 400 | 401), "{}", response.status);
        assert!(response.header("content-type").is_some());
    }
}
