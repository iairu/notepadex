//! Beyond Notepad++: the receiver of the NotepadEX Web Clipper, a Chrome
//! and Firefox extension (the `clipper/` folder of the repository) that
//! saves a web page, or the selection on it, as a Markdown note.
//!
//! Tools > Integrations > Web Clipper turns it on. The app then listens on
//! `http://127.0.0.1:<port>` (this computer only) and writes each clip it
//! is sent into the clippings folder, `Documents/NotepadEX/Clippings` by
//! default, with the page's title, address and the time in front matter.
//!
//! Other programs on this computer and the web pages open in a browser
//! must not be able to write notes, so a request is taken only when:
//!
//! - its `Host` is this computer (no DNS rebinding);
//! - it has no `Origin`, or the origin of a browser extension: a web page
//!   always sends its own origin, and it is refused;
//! - it carries the pairing key in `Authorization: Bearer <key>`: a random
//!   key the window shows, pasted once into the extension's options;
//! - a clip is sent as `application/json`, which no HTML form can send.
//!
//! The desktop app only: the web app cannot listen for connections.

// the web app has the window but no receiver, which writes the notes
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use std::path::PathBuf;

/// The settings file, in the settings folder.
const SETTINGS_FILE: &str = "clipper.ini";

/// The port the extension knows by default: the one after the MCP server's.
pub const DEFAULT_PORT: u16 = 39218;

/// Tools > Integrations > Web Clipper.
pub const CMD_CLIPPER: i32 = crate::resources::IDM_TOOL_INTEG_CLIPPER;

/// The largest note taken.
const MAX_CLIP: usize = 16 << 20;

/// The pairing key's name in [`crate::passwords`].
const KEY: &str = "clipper-key";

/// The receiver's settings, kept in `clipper.ini`, without the pairing key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub port: u16,
    /// The clippings folder; empty for the default one.
    pub folder: String,
    /// The pairing key the extension must send.
    pub key: String,
    /// Each clip is opened in a tab once it is saved.
    pub open_after: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            port: DEFAULT_PORT,
            folder: String::new(),
            key: String::new(),
            open_after: true,
        }
    }
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "enabled" => s.enabled = v == "1",
                "port" => {
                    s.port = v
                        .parse::<u16>()
                        .ok()
                        .filter(|p| *p >= 1024)
                        .unwrap_or(DEFAULT_PORT)
                }
                "folder" => s.folder = v.to_string(),
                "key" => s.key = v.to_string(),
                "open_after" => s.open_after = v == "1",
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "enabled={}\nport={}\nfolder={}\nkey={}\nopen_after={}\n",
            u8::from(self.enabled),
            self.port,
            self.folder,
            self.key,
            u8::from(self.open_after)
        )
    }

    pub fn load() -> Settings {
        crate::settings_json::stores::read(SETTINGS_FILE)
            .map(|t| Settings::parse(&t))
            .unwrap_or_default()
            .with_key()
    }

    /// Puts the pairing key in. One that an earlier version left in
    /// `clipper.ini` moves out of it.
    fn with_key(mut self) -> Settings {
        if self.key.is_empty() {
            self.key = crate::passwords::get(KEY).unwrap_or_default();
        } else if crate::passwords::put(KEY, &self.key) {
            // when it cannot be written now, the next start tries again
            let _ = self.write_file(true);
        }
        self
    }

    fn write_file(&self, key_kept: bool) -> std::io::Result<()> {
        let mut file = self.clone();
        if key_kept {
            file.key.clear();
        }
        crate::settings_json::stores::write(SETTINGS_FILE, &file.to_text())
    }

    fn store(&self) -> std::io::Result<()> {
        self.write_file(crate::passwords::put(KEY, &self.key))
    }

    /// The clippings folder in use.
    pub fn dir(&self) -> PathBuf {
        if self.folder.trim().is_empty() {
            default_dir()
        } else {
            PathBuf::from(self.folder.trim())
        }
    }
}

pub fn default_dir() -> PathBuf {
    crate::notes::notes_root().join("Clippings")
}

/// A new pairing key: 32 random bytes, in hex.
#[cfg(not(target_arch = "wasm32"))]
fn new_key() -> String {
    use sha2::Digest as _;
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        // no system randomness: the clock and the process, hashed, so the
        // key is at least not a constant
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let mut h = sha2::Sha256::new();
        h.update(t.to_le_bytes());
        h.update(std::process::id().to_le_bytes());
        bytes.copy_from_slice(&h.finalize());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(target_arch = "wasm32")]
fn new_key() -> String {
    String::new()
}

// ----- the note ------------------------------------------------------------

/// What the extension sends.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Clip {
    pub title: String,
    pub url: String,
    pub markdown: String,
    pub tags: Vec<String>,
}

impl Clip {
    pub fn from_json(v: &serde_json::Value) -> Result<Clip, String> {
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default();
        let markdown = text("markdown").to_string();
        if markdown.trim().is_empty() {
            return Err("the clip has no text".into());
        }
        let tags = v
            .get("tags")
            .and_then(|t| t.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|t| t.as_str())
                    .map(tag)
                    .filter(|t| !t.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Ok(Clip {
            title: one_line(text("title")),
            url: one_line(text("url")),
            markdown,
            tags,
        })
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A tag as Obsidian takes it: no spaces or `#`.
fn tag(s: &str) -> String {
    s.trim()
        .trim_start_matches('#')
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .filter(|c| !",[]{}#\"'".contains(*c))
        .collect()
}

/// A YAML string in double quotes.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The note: front matter (title, source, clipped, tags), then the title
/// as a heading unless the text starts with one, then the text.
pub fn note_text(clip: &Clip, clipped: &str) -> String {
    let mut out = String::from("---\n");
    if !clip.title.is_empty() {
        out.push_str(&format!("title: {}\n", quoted(&clip.title)));
    }
    if !clip.url.is_empty() {
        out.push_str(&format!("source: {}\n", quoted(&clip.url)));
    }
    out.push_str(&format!("clipped: {clipped}\n"));
    let mut tags = vec!["clippings".to_string()];
    for t in &clip.tags {
        if !tags.contains(t) {
            tags.push(t.clone());
        }
    }
    out.push_str(&format!("tags: [{}]\n", tags.join(", ")));
    out.push_str("---\n\n");
    let body = clip.markdown.replace("\r\n", "\n");
    let body = body.trim_matches('\n');
    if !clip.title.is_empty() && !body.starts_with("# ") {
        out.push_str(&format!("# {}\n\n", clip.title));
    }
    out.push_str(body);
    out.push('\n');
    out
}

/// A file name from a title: what no file name may hold becomes a space,
/// the names Windows keeps for devices get a `_`, and it stays short.
pub fn file_stem(title: &str, fallback: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|#^[]".contains(c) || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut stem = one_line(&cleaned);
    if stem.chars().count() > 100 {
        stem = stem.chars().take(100).collect::<String>();
    }
    let stem = stem
        .trim_matches(|c: char| c == '.' || c == ' ')
        .to_string();
    if stem.is_empty() {
        return fallback.to_string();
    }
    let base = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        format!("{stem}_")
    } else {
        stem
    }
}

/// Writes the note into `dir` as `<stem>.md`, or `<stem> 2.md` and so on
/// when the name is taken; never over another file.
#[cfg(not(target_arch = "wasm32"))]
pub fn save(dir: &std::path::Path, stem: &str, text: &str) -> std::io::Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    for n in 1..1000 {
        let name = if n == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem} {n}.md")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many notes of that name"))
}

// ----- the receiver ----------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
mod server {
    use super::*;
    use crate::mcp::http::{read_request, Request};
    use std::io::{BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    /// What a request needs to know.
    pub struct Config {
        pub key: String,
        pub dir: PathBuf,
        pub saved: mpsc::Sender<PathBuf>,
        pub wake: Arc<dyn Fn() + Send + Sync>,
    }

    /// A running receiver; dropping it stops it.
    pub struct Server {
        stop: Arc<AtomicBool>,
    }

    impl Server {
        pub fn start(port: u16, config: Config) -> std::io::Result<Server> {
            let listener = TcpListener::bind(("127.0.0.1", port))?;
            listener.set_nonblocking(true)?;
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = stop.clone();
            let config = Arc::new(config);
            std::thread::Builder::new()
                .name("clipper-server".into())
                .spawn(move || {
                    while !stopped.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let config = config.clone();
                                let _ = std::thread::Builder::new()
                                    .name("clipper-request".into())
                                    .spawn(move || {
                                        let _ = serve(stream, &config);
                                    });
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(200)),
                        }
                    }
                })?;
            Ok(Server { stop })
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// An answer.
    #[derive(Debug)]
    pub struct Response {
        pub status: u16,
        pub body: serde_json::Value,
        /// The extension's origin, allowed to read the answer.
        pub allow_origin: Option<String>,
    }

    fn answer(status: u16, body: serde_json::Value) -> Response {
        Response {
            status,
            body,
            allow_origin: None,
        }
    }

    fn error(status: u16, message: &str) -> Response {
        answer(status, serde_json::json!({ "error": message }))
    }

    /// The origin of a browser extension.
    fn extension_origin(origin: &str) -> bool {
        [
            "chrome-extension://",
            "moz-extension://",
            "safari-web-extension://",
        ]
        .iter()
        .any(|p| origin.starts_with(p) && origin.len() > p.len())
    }

    /// Compares in a time that doesn't depend on where they differ.
    fn same_key(a: &str, b: &str) -> bool {
        let (a, b) = (a.as_bytes(), b.as_bytes());
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }

    pub fn respond(config: &Config, req: &Request) -> Response {
        let local_host = req.header("host").is_some_and(crate::mcp::http::local);
        let origin = req.header("origin");
        if !local_host || origin.is_some_and(|o| !extension_origin(o)) {
            return error(403, "Forbidden");
        }
        let mut r = route(config, req);
        r.allow_origin = origin.map(str::to_string);
        r
    }

    fn route(config: &Config, req: &Request) -> Response {
        let path = req.path.split('?').next().unwrap_or_default();
        if req.method == "OPTIONS" {
            // the extension's preflight (only extension origins get here)
            return answer(204, serde_json::Value::Null);
        }
        let authorized = !config.key.is_empty()
            && req
                .header("authorization")
                .and_then(|v| v.strip_prefix("Bearer "))
                .is_some_and(|k| same_key(k.trim(), &config.key));
        if !authorized {
            return error(
                401,
                "Wrong pairing key: copy it from Tools > Integrations > Web Clipper",
            );
        }
        match (req.method.as_str(), path) {
            ("GET", "/ping") => answer(
                200,
                serde_json::json!({
                    "app": "NotepadEX",
                    "version": env!("CARGO_PKG_VERSION"),
                    "folder": config.dir.display().to_string(),
                }),
            ),
            ("POST", "/clip") => clip(config, req),
            (_, "/ping") | (_, "/clip") => error(405, "Method not allowed"),
            _ => error(404, "Not found"),
        }
    }

    fn clip(config: &Config, req: &Request) -> Response {
        let json = req
            .header("content-type")
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("application/json"));
        if !json {
            return error(415, "Send the clip as application/json");
        }
        if req.body.len() > MAX_CLIP {
            return error(413, "The clip is too large");
        }
        let clip = match serde_json::from_slice::<serde_json::Value>(&req.body)
            .map_err(|e| e.to_string())
            .and_then(|v| Clip::from_json(&v))
        {
            Ok(c) => c,
            Err(e) => return error(400, &e),
        };
        let secs = crate::platform::clock_secs();
        let clipped = crate::notes::format_date("yyyy-MM-dd HH:mm", secs);
        let fallback = crate::said!(
            "Clipping {}",
            crate::notes::format_date("yyyy-MM-dd HHmmss", secs)
        );
        let text = note_text(&clip, &clipped);
        match save(&config.dir, &file_stem(&clip.title, &fallback), &text) {
            Ok(path) => {
                let _ = config.saved.send(path.clone());
                (config.wake)();
                answer(
                    201,
                    serde_json::json!({ "path": path.display().to_string() }),
                )
            }
            Err(e) => error(500, &format!("Can't save the note: {e}")),
        }
    }

    fn reason(status: u16) -> &'static str {
        match status {
            200 => "OK",
            201 => "Created",
            204 => "No Content",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            413 => "Payload Too Large",
            415 => "Unsupported Media Type",
            _ => "Internal Server Error",
        }
    }

    fn serve(stream: TcpStream, config: &Config) -> std::io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        let mut writer = stream.try_clone()?;
        let mut reader = BufReader::new(stream);
        // one request a connection
        let Some(req) = read_request(&mut reader)? else {
            return Ok(());
        };
        let r = respond(config, &req);
        let body = if r.status == 204 {
            Vec::new()
        } else {
            serde_json::to_vec(&r.body).unwrap_or_default()
        };
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            r.status,
            reason(r.status),
            body.len()
        );
        if let Some(origin) = &r.allow_origin {
            head.push_str(&format!(
                "Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, POST\r\nAccess-Control-Allow-Headers: Authorization, Content-Type\r\nAccess-Control-Max-Age: 600\r\n"
            ));
        }
        head.push_str("\r\n");
        let mut answer = head.into_bytes();
        answer.extend(body);
        writer.write_all(&answer)?;
        crate::mcp::http::hang_up(reader)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn config(dir: &std::path::Path) -> (Config, mpsc::Receiver<PathBuf>) {
            let (tx, rx) = mpsc::channel();
            (
                Config {
                    key: "k3y".into(),
                    dir: dir.to_path_buf(),
                    saved: tx,
                    wake: Arc::new(|| {}),
                },
                rx,
            )
        }

        fn request(method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Request {
            let mut all = vec![("Host".to_string(), "127.0.0.1:39218".to_string())];
            all.extend(headers.iter().map(|(n, v)| (n.to_string(), v.to_string())));
            Request {
                method: method.into(),
                path: path.into(),
                headers: all,
                body: body.as_bytes().to_vec(),
            }
        }

        const AUTH: (&str, &str) = ("Authorization", "Bearer k3y");
        const JSON: (&str, &str) = ("Content-Type", "application/json");
        const EXT: (&str, &str) = ("Origin", "chrome-extension://abcdefghijklmnop");

        fn temp_dir(name: &str) -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("nex-clipper-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }

        #[test]
        fn saves_a_clip_from_the_extension() {
            let dir = temp_dir("save");
            let (c, rx) = config(&dir);
            let body = r##"{"title":"A: page?","url":"https://example.com/a","markdown":"Hello **world**","tags":["web dev","#rust"]}"##;
            let r = respond(&c, &request("POST", "/clip", &[AUTH, JSON, EXT], body));
            assert_eq!(r.status, 201, "{:?}", r.body);
            assert_eq!(r.allow_origin.as_deref(), Some(EXT.1));
            let path = rx.try_recv().unwrap();
            assert_eq!(path.file_name().unwrap(), "A page.md");
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("source: \"https://example.com/a\""), "{text}");
            assert!(text.contains("tags: [clippings, web-dev, rust]"), "{text}");
            assert!(text.ends_with("# A: page?\n\nHello **world**\n"), "{text}");
            // the same title again: a second note, the first one kept
            let r = respond(&c, &request("POST", "/clip", &[AUTH, JSON, EXT], body));
            assert_eq!(r.status, 201);
            assert_eq!(rx.try_recv().unwrap().file_name().unwrap(), "A page 2.md");
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn refuses_web_pages_other_hosts_and_wrong_keys() {
            let dir = temp_dir("refuse");
            let (c, rx) = config(&dir);
            let body = r#"{"title":"t","markdown":"x"}"#;
            let web = ("Origin", "https://evil.example");
            assert_eq!(
                respond(&c, &request("POST", "/clip", &[AUTH, JSON, web], body)).status,
                403
            );
            let null = ("Origin", "null");
            assert_eq!(
                respond(&c, &request("POST", "/clip", &[AUTH, JSON, null], body)).status,
                403
            );
            let preflight = respond(&c, &request("OPTIONS", "/clip", &[web], ""));
            assert_eq!(preflight.status, 403);
            assert!(preflight.allow_origin.is_none());
            let mut rebound = request("POST", "/clip", &[AUTH, JSON], body);
            rebound.headers[0].1 = "attacker.example:39218".into();
            assert_eq!(respond(&c, &rebound).status, 403);
            let wrong = ("Authorization", "Bearer nope");
            assert_eq!(
                respond(&c, &request("POST", "/clip", &[wrong, JSON, EXT], body)).status,
                401
            );
            assert_eq!(
                respond(&c, &request("POST", "/clip", &[JSON, EXT], body)).status,
                401
            );
            let form = ("Content-Type", "text/plain");
            assert_eq!(
                respond(&c, &request("POST", "/clip", &[AUTH, form], body)).status,
                415
            );
            assert_eq!(
                respond(&c, &request("GET", "/clip", &[AUTH], "")).status,
                405
            );
            assert_eq!(
                respond(
                    &c,
                    &request("POST", "/clip", &[AUTH, JSON], r#"{"markdown":" "}"#)
                )
                .status,
                400
            );
            assert!(rx.try_recv().is_err());
            assert!(!dir.exists());
            // no key set: nothing is taken
            let (mut c, _rx) = config(&dir);
            c.key.clear();
            let empty = ("Authorization", "Bearer ");
            assert_eq!(
                respond(&c, &request("GET", "/ping", &[empty], "")).status,
                401
            );
        }

        #[test]
        fn answers_the_extensions_preflight_and_ping() {
            let dir = temp_dir("ping");
            let (c, _rx) = config(&dir);
            let r = respond(&c, &request("OPTIONS", "/clip", &[EXT], ""));
            assert_eq!(r.status, 204);
            assert_eq!(r.allow_origin.as_deref(), Some(EXT.1));
            let moz = ("Origin", "moz-extension://7c1f-uuid");
            let r = respond(&c, &request("GET", "/ping", &[AUTH, moz], ""));
            assert_eq!(r.status, 200);
            assert_eq!(r.body["app"], "NotepadEX");
        }

        #[test]
        fn serves_over_tcp() {
            use std::io::Read;
            let dir = temp_dir("tcp");
            let (c, rx) = config(&dir);
            let port = TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let server = Server::start(port, c).unwrap();
            let body = r#"{"title":"Over TCP","markdown":"text","selection":true}"#;
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(
                s,
                "POST /clip HTTP/1.1\r\nHost: localhost:{port}\r\nAuthorization: Bearer k3y\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");
            assert!(answer.contains("Over TCP.md"), "{answer}");
            assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
            drop(server);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

// ----- the window --------------------------------------------------------------

/// The receiver of this window, and Tools > Integrations > Web Clipper.
#[derive(Default)]
pub struct Clipper {
    /// The settings, read once.
    settings: Option<Settings>,
    /// The window is open, with the settings being edited.
    editing: Option<Settings>,
    /// The key is shown in the window.
    show_key: bool,
    /// What the receiver is doing.
    status: String,
    #[cfg(not(target_arch = "wasm32"))]
    server: Option<server::Server>,
    /// The settings the receiver runs with.
    #[cfg(not(target_arch = "wasm32"))]
    running: Option<Settings>,
    #[cfg(not(target_arch = "wasm32"))]
    saved: Option<std::sync::mpsc::Receiver<PathBuf>>,
    /// A port it could not listen on, and when it last tried.
    #[cfg(not(target_arch = "wasm32"))]
    failed: Option<(Settings, std::time::Instant)>,
}

impl Clipper {
    /// `settings.json` changed them: read again at the next frame.
    pub fn reload_settings(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if crate::vault::is_away() {
            // the pairing key cannot be read: when NotepadEX is unlocked
            return;
        }
        self.settings = None;
    }
}

impl std::fmt::Debug for Clipper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clipper")
            .field("status", &self.status)
            .finish()
    }
}

/// Runs Tools > Integrations > Web Clipper; false for other commands.
pub fn run(app: &mut App, id: i32) -> bool {
    if id != CMD_CLIPPER {
        return false;
    }
    let s = app
        .clipper
        .settings
        .get_or_insert_with(Settings::load)
        .clone();
    app.clipper.editing = Some(s);
    true
}

/// Every frame: starts or stops the receiver as the settings say, opens
/// the notes it saved, and shows the window.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    receive(app, ctx);
    window(app, ctx);
}

#[cfg(not(target_arch = "wasm32"))]
impl Clipper {
    /// The program ends: another window may have the port.
    pub fn stop(&mut self) {
        self.server = None;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn receive(app: &mut App, ctx: &egui::Context) {
    let s = app
        .clipper
        .settings
        .get_or_insert_with(Settings::load)
        .clone();
    let want = s.enabled.then(|| s.clone());
    if app.clipper.running != want {
        app.clipper.server = None;
        app.clipper.saved = None;
        app.clipper.running = None;
        app.clipper.status.clear();
        if let Some(s) = want {
            start(app, ctx, s);
        }
    }
    let saved: Vec<PathBuf> = match &app.clipper.saved {
        Some(rx) => rx.try_iter().collect(),
        None => return,
    };
    for path in saved {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if s.open_after {
            app.open_path(&path);
        }
        app.notify(ctx, crate::said!("Clipped \"{name}\""));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start(app: &mut App, ctx: &egui::Context, s: Settings) {
    // another window (or program) has the port: try again now and then
    if let Some((failed, when)) = &app.clipper.failed {
        if *failed == s && when.elapsed() < std::time::Duration::from_secs(5) {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
            return;
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let repaint = ctx.clone();
    let config = server::Config {
        key: s.key.clone(),
        dir: s.dir(),
        saved: tx,
        wake: std::sync::Arc::new(move || repaint.request_repaint()),
    };
    match server::Server::start(s.port, config) {
        Ok(server) => {
            app.clipper.status = format!(
                "Listening at http://127.0.0.1:{}. Only this computer can connect, with the pairing key.",
                s.port
            );
            app.clipper.server = Some(server);
            app.clipper.saved = Some(rx);
            app.clipper.running = Some(s);
            app.clipper.failed = None;
        }
        Err(e) => {
            app.clipper.status = format!(
                "Can't listen on port {}: {e}. Another NotepadEX window or program may be using it; choose another port.",
                s.port
            );
            app.clipper.failed = Some((s, std::time::Instant::now()));
        }
    }
}

fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut s) = app.clipper.editing.take() else {
        return;
    };
    let web = crate::platform::IS_WEB;
    let mut open = true;
    let mut done = false;
    let mut port = s.port.to_string();
    if crate::os_window::escaped(ctx, egui::Id::unique("clipper_window")) {
        open = false;
    }
    egui::Window::new("Web Clipper")
        .id(egui::Id::unique("clipper_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(480.0)
        .show(ctx, |ui| {
            ui.label(
                "The NotepadEX Web Clipper extension for Chrome and Firefox saves a web page, \
                 or the selection on it, as a Markdown note in the clippings folder.",
            );
            ui.add_space(4.0);
            if web {
                ui.weak("The receiver is part of the desktop app; the web app can't listen for the extension.");
            }
            ui.add_enabled_ui(!web, |ui| {
                ui.checkbox(&mut s.enabled, "Receive clips from the browser extension");
                egui::Grid::new("clipper_grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Port:");
                        if ui
                            .add(egui::TextEdit::singleline(&mut port).desired_width(60.0))
                            .changed()
                        {
                            if let Ok(p) = port.trim().parse::<u16>() {
                                if p >= 1024 {
                                    s.port = p;
                                }
                            }
                        }
                        ui.end_row();
                        ui.label("Folder:");
                        crate::narrow::row(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut s.folder)
                                    .hint_text(default_dir().display().to_string())
                                    .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                            );
                            if ui.button("...").on_hover_text("Browse").clicked() {
                                if let Some(dir) = crate::platform::pick_folder() {
                                    s.folder = dir.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Pairing key:");
                        crate::narrow::row(ui, |ui| {
                            if s.key.is_empty() {
                                // one that is there may be readable again
                                s.key = crate::passwords::get(KEY).unwrap_or_else(new_key);
                            }
                            let mut shown = if app.clipper.show_key {
                                s.key.clone()
                            } else {
                                "\u{2022}".repeat(16)
                            };
                            ui.add(
                                egui::TextEdit::singleline(&mut shown)
                                    .interactive(false)
                                    .desired_width(160.0),
                            );
                            let eye = if app.clipper.show_key { "Hide" } else { "Show" };
                            if ui.button(eye).clicked() {
                                app.clipper.show_key = !app.clipper.show_key;
                            }
                            if ui.button("Copy").clicked() {
                                crate::conceal::copy(ctx, s.key.clone());
                            }
                            if ui
                                .button("New Key")
                                .on_hover_text("The extension must be given the new key")
                                .clicked()
                            {
                                s.key = new_key();
                            }
                        });
                        ui.end_row();
                    });
                ui.checkbox(&mut s.open_after, "Open each clip once it is saved");
            });
            ui.add_space(4.0);
            ui.weak(
                "Install the extension from the clipper folder of NotepadEX's source, \
                 then paste the pairing key and the port into its options.",
            );
            if !web {
                let status = if !s.enabled {
                    "Off. Nothing listens.".to_string()
                } else if app.clipper.status.is_empty() {
                    "Starts when saved.".to_string()
                } else {
                    app.clipper.status.clone()
                };
                ui.label(status);
            }
            ui.separator();
            crate::narrow::row(ui, |ui| {
                if ui.button("Save").clicked() {
                    match s.store() {
                        Ok(()) => {
                            app.clipper.settings = Some(s.clone());
                            done = true;
                        }
                        Err(e) => app.notify(ctx, format!("Can't save the settings: {e}")),
                    }
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if !web && ui.button("Open Folder").clicked() {
                    let dir = s.dir();
                    match std::fs::create_dir_all(&dir) {
                        Ok(()) => app.panels.add_folder(dir),
                        Err(e) => app.notify(ctx, crate::said!("Can't make \"{}\": {e}", dir.display())),
                    }
                }
            });
        });
    if open && !done {
        app.clipper.editing = Some(s);
    } else {
        app.clipper.show_key = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let s = Settings {
            enabled: true,
            port: 40000,
            folder: "C:\\Notes\\Web".into(),
            key: "abc".into(),
            open_after: false,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        let d = Settings::parse("port=80\n");
        assert_eq!(d.port, DEFAULT_PORT);
        assert!(!d.enabled && d.open_after);
    }

    #[test]
    fn file_names_from_titles() {
        assert_eq!(
            file_stem("How to: use * wildcards?", "x"),
            "How to use wildcards"
        );
        assert_eq!(file_stem("  ...  ", "Clipping 1"), "Clipping 1");
        assert_eq!(file_stem("con", "x"), "con_");
        assert_eq!(file_stem("COM1.txt", "x"), "COM1.txt_");
        assert_eq!(file_stem("Company", "x"), "Company");
        assert_eq!(file_stem("../../etc/passwd", "x"), "etc passwd");
        assert_eq!(file_stem(&"a".repeat(300), "x").len(), 100);
    }

    #[test]
    fn note_has_front_matter_and_a_heading() {
        let clip = Clip {
            title: "Say \"hi\"".into(),
            url: "https://example.com/".into(),
            markdown: "\r\nBody\r\n".into(),
            tags: vec!["clippings".into(), "x".into()],
        };
        assert_eq!(
            note_text(&clip, "2026-12-20 19:48"),
            "---\ntitle: \"Say \\\"hi\\\"\"\nsource: \"https://example.com/\"\nclipped: 2026-12-20 19:48\ntags: [clippings, x]\n---\n\n# Say \"hi\"\n\nBody\n"
        );
        let own_heading = Clip {
            markdown: "# Already\n\ntext".into(),
            ..clip
        };
        assert!(note_text(&own_heading, "d").ends_with("---\n\n# Already\n\ntext\n"));
    }

    #[test]
    fn clips_from_json() {
        let v = serde_json::json!({"title": "a\n b", "markdown": "m", "tags": ["x y", 3, "#z"], "selection": true});
        let c = Clip::from_json(&v).unwrap();
        assert_eq!(c.title, "a b");
        assert_eq!(c.tags, vec!["x-y", "z"]);
        assert!(Clip::from_json(&serde_json::json!({"title": "t"})).is_err());
    }
}
