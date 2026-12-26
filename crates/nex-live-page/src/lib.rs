//! The web server of the live preview (View > Live Preview in Browser): it
//! serves one folder of web pages, and the pages update in the browser as
//! their files are edited, also before they are saved.
//!
//! What it lets in:
//!
//! - It listens on 127.0.0.1 only. [`Preview::let_phones_in`] opens a second
//!   door, on one address of the local network, with a key of its own; it
//!   answers only addresses of private networks.
//! - Every request needs the key, so that other programs and users of this
//!   computer, and others on the network, get nothing. The link that
//!   NotepadEX opens has it; the browser then keeps it in a cookie that
//!   scripts and other sites cannot use, and the key is gone from the
//!   address.
//! - `Host` must be a numeric address or localhost (no DNS rebinding), and
//!   what other sites try to load from here is refused.
//! - Only files in the folder are served: nothing hidden, nothing a link
//!   leads to elsewhere, and no lists of files.
//!
//! How a page updates: a small script ([`CLIENT`]) is put into every page
//! that is served. It listens to `/__notepadex/events`, where the server
//! names each file that changed.

mod files;
mod request;

pub use files::is_page;

use files::Found;
use request::Request;
use std::collections::HashMap;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLIENT: &str = include_str!("client.js");
/// Where the server's own answers are.
const OWN: &str = "/__notepadex/";
/// Files up to this size are compared by what is in them.
const COMPARED: u64 = 4 << 20;
/// Connections at a time, for each door.
const CONNECTIONS: usize = 128;
/// Files looked at for changes.
const KNOWN: usize = 5000;
/// Missing files remembered for the user.
const MISSING: usize = 20;
/// How often files are looked at while somebody sees a page.
const LOOK: Duration = Duration::from_millis(400);
/// A file that another program is writing is looked at again so soon.
const SETTLE: Duration = Duration::from_millis(120);

type Make = Box<dyn FnOnce() -> String + Send>;

/// The text of a file as it is in the editor, made when it is needed.
#[derive(Clone)]
pub struct Text {
    revision: u64,
    text: Arc<LazyLock<String, Make>>,
}

impl Text {
    /// `revision` is another one whenever the text is.
    pub fn new(revision: u64, make: impl FnOnce() -> String + Send + 'static) -> Text {
        Text {
            revision,
            text: Arc::new(LazyLock::new(Box::new(make))),
        }
    }
}

/// What tells whether a file may have changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stamp {
    Gone,
    Editor(u64),
    Disk(Option<SystemTime>, u64),
}

#[derive(Clone, Copy)]
struct Known {
    stamp: Stamp,
    /// Of what was served.
    print: u64,
    /// The stamp it had when it was last looked at, when that is new.
    settling: Option<Stamp>,
}

struct State {
    /// Grows with every change. Starts with the time, so that a page of an
    /// earlier preview does not take a new one for older than itself.
    version: u64,
    /// The files that changed, as the pages name them, and when.
    changes: HashMap<String, u64>,
    /// The files with changes in the editor.
    open: HashMap<PathBuf, Text>,
    /// The files that were asked for.
    known: HashMap<PathBuf, Known>,
    missing: Vec<String>,
}

struct Shared {
    /// Canonical.
    root: PathBuf,
    state: Mutex<State>,
    /// A file changed, or a door closes.
    changed: Condvar,
    /// The files have to be looked at.
    look: Condvar,
    stop: AtomicBool,
    /// Pages that listen, at all doors.
    viewers: AtomicUsize,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Notes what a file has now. When it had something else before, all
    /// pages that listen are told.
    fn note(&self, state: &mut State, path: &Path, stamp: Stamp, print: u64) {
        let now = Known {
            stamp,
            print,
            settling: None,
        };
        let before = state.known.get(path).copied();
        if before.is_none() && state.known.len() >= KNOWN {
            return;
        }
        state.known.insert(path.to_path_buf(), now);
        if before.is_some_and(|b| b.print != print) {
            if let Some(name) = files::relative(&self.root, path) {
                state.version += 1;
                let version = state.version;
                state.changes.insert(name, version);
                self.changed.notify_all();
            }
        }
    }

    /// Looks for changes until the preview ends.
    fn watch(&self) {
        let mut state = self.state();
        while !self.stop.load(Ordering::Relaxed) {
            let mut soon = false;
            let paths: Vec<PathBuf> = state.known.keys().cloned().collect();
            for path in paths {
                // (the disk may be slow: requests go on meanwhile)
                let text = state.open.get(&path).cloned();
                drop(state);
                let found = stamp_of(&path, text.as_ref());
                state = self.state();
                let Some(known) = state.known.get_mut(&path) else {
                    continue;
                };
                if known.stamp == found {
                    known.settling = None;
                    continue;
                }
                if text.is_none() && known.settling != Some(found) {
                    known.settling = Some(found);
                    soon = true;
                    continue;
                }
                drop(state);
                let print = match read(&path, text.as_ref(), found) {
                    Body::Bytes(b) => print_of(&b),
                    Body::Large(_) => print_of(format!("{found:?}").as_bytes()),
                    Body::None => 0,
                };
                state = self.state();
                // the editor may have gone on
                let revision = |t: &Text| t.revision;
                if state.open.get(&path).map(revision) == text.as_ref().map(revision) {
                    self.note(&mut state, &path, found, print);
                } else {
                    soon = true;
                }
            }
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            state = if soon {
                let (state, _) =
                    (self.look.wait_timeout(state, SETTLE)).unwrap_or_else(|e| e.into_inner());
                state
            } else if self.viewers.load(Ordering::Relaxed) > 0 {
                let (state, _) =
                    (self.look.wait_timeout(state, LOOK)).unwrap_or_else(|e| e.into_inner());
                state
            } else {
                self.look.wait(state).unwrap_or_else(|e| e.into_inner())
            };
        }
    }
}

/// (the disk may be slow: not while the state is locked)
fn stamp_of(path: &Path, text: Option<&Text>) -> Stamp {
    if let Some(t) = text {
        return Stamp::Editor(t.revision);
    }
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => Stamp::Disk(m.modified().ok(), m.len()),
        _ => Stamp::Gone,
    }
}

enum Body {
    Bytes(Vec<u8>),
    /// Sent from the disk as it is.
    Large(u64),
    None,
}

/// What a file has, as it is served: texts of the editor in UTF-8.
fn read(path: &Path, text: Option<&Text>, stamp: Stamp) -> Body {
    if let Some(t) = text {
        return Body::Bytes(t.text.as_bytes().to_vec());
    }
    match stamp {
        Stamp::Disk(_, size) if size > COMPARED && !is_page(path) => Body::Large(size),
        Stamp::Disk(..) => std::fs::read(path).map_or(Body::None, |b| Body::Bytes(plain(b))),
        _ => Body::None,
    }
}

/// Without a byte order mark, and UTF-16 as UTF-8: so a file is the same
/// when it is saved as it was in the editor.
fn plain(bytes: Vec<u8>) -> Vec<u8> {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks().0.iter().map(|c| unit(*c)).collect();
        String::from_utf16_lossy(&units).into_bytes()
    };
    match bytes.as_slice() {
        [0xef, 0xbb, 0xbf, rest @ ..] => rest.to_vec(),
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => bytes,
    }
}

fn print_of(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    // (0 is for a file that is not there)
    h.finish().max(1)
}

/// Compares in a time that does not tell where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |all, (a, b)| all | (a ^ b))
            == 0
}

fn new_key() -> std::io::Result<String> {
    let mut bytes = [0u8; 20];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether an address is one of a home or office network, or of a VPN.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            a.is_private() || a.is_link_local() || (x == 100 && (64..128).contains(&y))
        }
        IpAddr::V6(_) => false,
    }
}

/// An address that listens, with the key it asks for.
struct Door {
    at: SocketAddr,
    key: String,
    stop: AtomicBool,
    connections: AtomicUsize,
    /// Pages that listen.
    viewers: AtomicUsize,
}

impl Door {
    fn open(
        shared: &Arc<Shared>,
        ip: Ipv4Addr,
        port: u16,
        key: String,
    ) -> std::io::Result<Arc<Door>> {
        let listener = match TcpListener::bind((ip, port)) {
            Err(_) if port != 0 => TcpListener::bind((ip, 0))?,
            other => other?,
        };
        let door = Arc::new(Door {
            at: listener.local_addr()?,
            key,
            stop: AtomicBool::new(false),
            connections: AtomicUsize::new(0),
            viewers: AtomicUsize::new(0),
        });
        let (shared, this) = (shared.clone(), door.clone());
        std::thread::Builder::new()
            .name("live-preview".into())
            .spawn(move || this.answer(&listener, &shared))?;
        Ok(door)
    }

    fn answer(self: Arc<Self>, listener: &TcpListener, shared: &Arc<Shared>) {
        loop {
            let accepted = listener.accept();
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            let Ok((stream, from)) = accepted else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let welcome = from.ip().is_loopback() || is_private(from.ip());
            if !welcome || self.connections.load(Ordering::Relaxed) >= CONNECTIONS {
                continue;
            }
            let (door, shared) = (Counted::new(&self), shared.clone());
            let _ = std::thread::Builder::new()
                .name("live-preview-request".into())
                .spawn(move || {
                    let _ = serve(stream, &door.0, &shared);
                });
        }
    }

    fn close(&self, shared: &Shared) {
        self.stop.store(true, Ordering::Relaxed);
        // so that it stops waiting for the next one
        let _ = TcpStream::connect_timeout(&self.at, Duration::from_millis(300));
        let _state = shared.state();
        shared.changed.notify_all();
    }

    fn cookie(&self) -> String {
        // (cookies are for all ports of an address)
        format!("notepadex-live-{}", self.at.port())
    }

    /// The link that opens a page of the folder.
    fn link(&self, page: &str) -> String {
        format!(
            "http://{}{OWN}open?key={}&page={}",
            self.at,
            self.key,
            files::encode(page)
        )
    }
}

/// A connection, counted while it lasts.
struct Counted(Arc<Door>);

impl Counted {
    fn new(door: &Arc<Door>) -> Counted {
        door.connections.fetch_add(1, Ordering::Relaxed);
        Counted(door.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A folder that is served; dropping it ends that.
pub struct Preview {
    shared: Arc<Shared>,
    here: Arc<Door>,
    phones: Option<Arc<Door>>,
}

impl Preview {
    /// Serves `root` to the browsers of this computer. With the
    /// [`Preview::again`] of an earlier preview its pages go on by
    /// themselves.
    pub fn start(root: &Path, again: Option<(u16, String)>) -> std::io::Result<Preview> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let shared = Arc::new(Shared {
            root: root.canonicalize()?,
            state: Mutex::new(State {
                version: now.map_or(1, |d| d.as_millis() as u64),
                changes: HashMap::new(),
                open: HashMap::new(),
                known: HashMap::new(),
                missing: Vec::new(),
            }),
            changed: Condvar::new(),
            look: Condvar::new(),
            stop: AtomicBool::new(false),
            viewers: AtomicUsize::new(0),
        });
        let (port, key) = match again {
            Some(again) => again,
            None => (0, new_key()?),
        };
        let here = Door::open(&shared, Ipv4Addr::LOCALHOST, port, key)?;
        let preview = Preview {
            shared: shared.clone(),
            here,
            phones: None,
        };
        std::thread::Builder::new()
            .name("live-preview-files".into())
            .spawn(move || shared.watch())?;
        Ok(preview)
    }

    /// The port and the key, for [`Preview::start`].
    pub fn again(&self) -> (u16, String) {
        (self.here.at.port(), self.here.key.clone())
    }

    /// The folder, canonical.
    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    /// The name of a file in the folder, with `/`; None when it is not
    /// served.
    pub fn name_of(&self, path: &Path) -> Option<String> {
        files::relative(&self.shared.root, &path.canonicalize().ok()?)
    }

    /// The files with changes that are not saved, by their canonical paths.
    /// All others are served from the disk.
    pub fn set_open(&self, open: HashMap<PathBuf, Text>) {
        self.shared.state().open = open;
        self.shared.look.notify_all();
    }

    /// The link that opens a page here. It has the key.
    pub fn link(&self, page: &str) -> String {
        self.here.link(page)
    }

    /// The address of a page as the browser shows it, without the key.
    pub fn address(&self, page: &str) -> String {
        format!("http://{}/{}", self.here.at, files::encode(page))
    }

    /// Lets devices of the local network in, at the address `ip` of this
    /// computer. They need a link with another key, a new one every time.
    pub fn let_phones_in(&mut self, ip: Ipv4Addr) -> std::io::Result<()> {
        self.keep_phones_out();
        if !(ip.is_loopback() || is_private(ip.into())) {
            return Err(std::io::Error::other(
                "this address can be reached from the internet",
            ));
        }
        let port = self.here.at.port();
        self.phones = Some(Door::open(&self.shared, ip, port, new_key()?)?);
        Ok(())
    }

    /// Ends what [`Preview::let_phones_in`] began, also for pages that are
    /// open on them.
    pub fn keep_phones_out(&mut self) {
        if let Some(door) = self.phones.take() {
            door.close(&self.shared);
        }
    }

    /// The link for a phone. It has the key.
    pub fn phone_link(&self, page: &str) -> Option<String> {
        self.phones.as_ref().map(|d| d.link(page))
    }

    /// How many pages are shown on this computer, and on other devices.
    pub fn viewers(&self) -> (usize, usize) {
        let of = |d: &Arc<Door>| d.viewers.load(Ordering::Relaxed);
        (of(&self.here), self.phones.as_ref().map_or(0, of))
    }

    /// Files that pages asked for and that are not in the folder.
    pub fn missing(&self) -> Vec<String> {
        self.shared.state().missing.clone()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.keep_phones_out();
        self.shared.stop.store(true, Ordering::Relaxed);
        self.here.close(&self.shared);
        self.shared.look.notify_all();
    }
}

// ----- answers ---------------------------------------------------------------

fn head(out: &mut TcpStream, status: &str, headers: &[(&str, &str)]) -> std::io::Result<()> {
    let mut text = format!("HTTP/1.1 {status}\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str(
        "Cache-Control: no-store\r\nCross-Origin-Resource-Policy: same-origin\r\n\
         Connection: close\r\n\r\n",
    );
    out.write_all(text.as_bytes())
}

/// A short answer in words.
fn say(out: &mut TcpStream, status: &str, text: &str) -> std::io::Result<()> {
    let body = format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\">\
         <title>NotepadEX</title><body style=\"font:16px system-ui;margin:3em\"><p>{text}</p>"
    );
    head(
        out,
        status,
        &[
            ("Content-Type", "text/html; charset=utf-8"),
            ("Content-Length", &body.len().to_string()),
        ],
    )?;
    out.write_all(body.as_bytes())
}

/// Whether `Host` is an address or this computer's name for itself: a name
/// of the web that leads here is somebody's trick.
fn host_is_address(host: &str) -> bool {
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    name.eq_ignore_ascii_case("localhost") || name.parse::<Ipv4Addr>().is_ok()
}

fn serve(stream: TcpStream, door: &Door, shared: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut out = stream.try_clone()?;
    let mut from = BufReader::new(stream);
    if let Some(req) = Request::read(&mut from) {
        respond(&mut out, &req, door, shared)?;
    } else {
        say(&mut out, "400 Bad Request", "This is not a request.")?;
    }
    // closed at once, an answer on its way could be lost when something the
    // browser sent was not read
    out.shutdown(Shutdown::Write)?;
    from.get_ref()
        .set_read_timeout(Some(Duration::from_secs(1)))?;
    let _ = std::io::copy(&mut from.take(1 << 20), &mut std::io::sink());
    Ok(())
}

fn respond(
    out: &mut TcpStream,
    req: &Request,
    door: &Door,
    shared: &Shared,
) -> std::io::Result<()> {
    if !req.header("host").is_some_and(host_is_address) {
        return say(out, "403 Forbidden", "Wrong address.");
    }
    // the link of NotepadEX: the key moves into a cookie
    if req.path == format!("{OWN}open") {
        if !req.value("key").is_some_and(|k| same(&k, &door.key)) {
            return refuse(out);
        }
        // (put together again, so that it stays a page of this server)
        let page = req.value("page").unwrap_or_default();
        let page = files::encode(page.trim_start_matches('/'));
        let cookie = format!(
            "{}={}; Path=/; HttpOnly; SameSite=Lax",
            door.cookie(),
            door.key
        );
        return head(
            out,
            "303 See Other",
            &[
                ("Location", &format!("/{page}")),
                ("Set-Cookie", &cookie),
                ("Referrer-Policy", "no-referrer"),
                ("Content-Length", "0"),
            ],
        );
    }
    // Another site may lead here, but not load anything into itself. (The
    // cookie goes along when it is on another port of this computer.)
    let site = req.header("sec-fetch-site").unwrap_or("none");
    let navigates = req.header("sec-fetch-mode") == Some("navigate")
        && req.header("sec-fetch-dest") == Some("document");
    if !(matches!(site, "none" | "same-origin") || navigates)
        || !req
            .cookie(&door.cookie())
            .is_some_and(|k| same(k, &door.key))
    {
        return refuse(out);
    }
    if !matches!(req.method.as_str(), "GET" | "HEAD") {
        return say(
            out,
            "405 Method Not Allowed",
            "The live preview only shows files. A form that sends something needs a real server.",
        );
    }
    match req.path.strip_prefix(OWN) {
        Some("live.js") => {
            head(
                out,
                "200 OK",
                &[
                    ("Content-Type", "text/javascript; charset=utf-8"),
                    ("Content-Length", &CLIENT.len().to_string()),
                ],
            )?;
            out.write_all(CLIENT.as_bytes())
        }
        Some("events") => events(out, req, door, shared),
        Some(_) => say(out, "404 Not Found", "Nothing is here."),
        None => file(out, req, shared),
    }
}

fn refuse(out: &mut TcpStream) -> std::io::Result<()> {
    say(
        out,
        "403 Forbidden",
        "This live preview opens only with its link. In NotepadEX, choose \
         View &gt; Live Preview in Browser again.",
    )
}

fn file(out: &mut TcpStream, req: &Request, shared: &Shared) -> std::io::Result<()> {
    let path = match files::find(&shared.root, &req.path) {
        Found::File(path) => path,
        Found::Folder => {
            // (put together again: `//name` would be another server)
            let path = files::decode(&req.path).unwrap_or_default();
            let to = format!("/{}/", files::encode(path.trim_matches('/')));
            return head(
                out,
                "302 Found",
                &[("Location", &to), ("Content-Length", "0")],
            );
        }
        Found::Nothing(path) => return missing(out, req, shared, Some(&path)),
        Found::Refused => return missing(out, req, shared, None),
    };
    // the version first: what changes after this is told to the page
    let (version, text) = {
        let state = shared.state();
        (state.version, state.open.get(&path).cloned())
    };
    let stamp = stamp_of(&path, text.as_ref());
    let (mime, is_text) = files::kind(&path);
    let mut bytes = match read(&path, text.as_ref(), stamp) {
        Body::Bytes(b) => b,
        Body::Large(size) => {
            let print = print_of(format!("{stamp:?}").as_bytes());
            shared.note(&mut shared.state(), &path, stamp, print);
            return send(out, req, mime, size, &mut File::open(&path)?);
        }
        Body::None => return missing(out, req, shared, Some(&path)),
    };
    {
        let mut state = shared.state();
        shared.note(&mut state, &path, stamp, print_of(&bytes));
        state.missing.retain(|m| *m != req.path);
    }
    // other character sets are named in the page, or guessed by the browser
    let utf8 = is_text && std::str::from_utf8(&bytes).is_ok();
    if mime == "text/html" {
        let name = files::relative(&shared.root, &path).unwrap_or_default();
        let script = format!(
            "<script src=\"{OWN}live.js\" data-notepadex=\"{version}\" data-page=\"{}\" async></script>",
            files::encode(&name)
        );
        let place = files::script_place(&bytes);
        bytes.splice(place..place, script.into_bytes());
    }
    let mime = if utf8 {
        format!("{mime}; charset=utf-8")
    } else {
        mime.to_owned()
    };
    let size = bytes.len() as u64;
    send(out, req, &mime, size, &mut std::io::Cursor::new(bytes))
}

/// `path`, when it may come to be there.
fn missing(
    out: &mut TcpStream,
    req: &Request,
    shared: &Shared,
    path: Option<&Path>,
) -> std::io::Result<()> {
    let mut state = shared.state();
    if let Some(path) = path {
        shared.note(&mut state, path, Stamp::Gone, 0);
    }
    // (every browser asks for this one)
    if req.path != "/favicon.ico"
        && state.missing.len() < MISSING
        && !state.missing.contains(&req.path)
    {
        state.missing.push(req.path.clone());
    }
    drop(state);
    say(
        out,
        "404 Not Found",
        "This file is not in the folder of the live preview.",
    )
}

/// The first and the last byte of `Range: bytes=...`. Only one range, as
/// videos ask for it.
fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (from, to) = value.strip_prefix("bytes=")?.split_once('-')?;
    let last = size.checked_sub(1)?;
    let (from, to) = match (from.trim(), to.trim()) {
        ("", n) => (size.saturating_sub(n.parse().ok()?), last),
        (n, "") => (n.parse().ok()?, last),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(last)),
    };
    (from <= to).then_some((from, to))
}

fn send(
    out: &mut TcpStream,
    req: &Request,
    mime: &str,
    size: u64,
    from: &mut (impl Read + Seek),
) -> std::io::Result<()> {
    let part = req.header("range").and_then(|r| range(r, size));
    let (status, start, length) = match part {
        Some((a, b)) => ("206 Partial Content", a, b - a + 1),
        None => ("200 OK", 0, size),
    };
    let length_text = length.to_string();
    let range_text = format!(
        "bytes {start}-{}/{size}",
        (start + length).saturating_sub(1)
    );
    let mut headers = vec![
        ("Content-Type", mime),
        ("Content-Length", length_text.as_str()),
        ("Accept-Ranges", "bytes"),
    ];
    if part.is_some() {
        headers.push(("Content-Range", &range_text));
    }
    head(out, status, &headers)?;
    if req.method != "HEAD" {
        from.seek(SeekFrom::Start(start))?;
        std::io::copy(&mut from.take(length), out)?;
    }
    Ok(())
}

/// Tells a page which files change, until it is closed.
fn events(out: &mut TcpStream, req: &Request, door: &Door, shared: &Shared) -> std::io::Result<()> {
    struct Viewer<'a>(&'a AtomicUsize, &'a AtomicUsize);
    impl Drop for Viewer<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::Relaxed);
            self.1.fetch_sub(1, Ordering::Relaxed);
        }
    }
    // after a connection was lost the browser says what it knows
    let known = (req.header("last-event-id").map(str::to_owned))
        .or_else(|| req.value("since"))
        .and_then(|v| v.parse::<u64>().ok());
    head(out, "200 OK", &[("Content-Type", "text/event-stream")])?;
    door.viewers.fetch_add(1, Ordering::Relaxed);
    shared.viewers.fetch_add(1, Ordering::Relaxed);
    let _viewer = Viewer(&door.viewers, &shared.viewers);
    let mut state = shared.state();
    shared.look.notify_all();
    let mut since = known.unwrap_or(state.version);
    loop {
        if door.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut changed: Vec<(u64, String)> = (state.changes.iter())
            .filter(|(_, v)| **v > since)
            .map(|(name, v)| (*v, name.clone()))
            .collect();
        changed.sort();
        if changed.is_empty() {
            let (s, waited) = (shared.changed.wait_timeout(state, Duration::from_secs(5)))
                .unwrap_or_else(|e| e.into_inner());
            state = s;
            if waited.timed_out() {
                // finds out whether the page is still there
                drop(state);
                out.write_all(b": here\n\n")?;
                state = shared.state();
            }
            continue;
        }
        drop(state);
        for (version, name) in changed {
            since = version;
            let name = files::encode(&name);
            out.write_all(format!("id: {version}\ndata: {name}\n\n").as_bytes())?;
        }
        state = shared.state();
    }
}

#[cfg(test)]
mod tests;
