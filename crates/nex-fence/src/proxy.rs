//! The way out for programs: a proxy in NotepadEX, on this computer only,
//! with a port and a password for each program. It asks for every connection
//! whether the program may have it, and notes it in the log ([`crate::log`]).
//!
//! Programs learn of it by the usual variables (`HTTPS_PROXY` and so on).
//! What is encrypted stays so: it sees the name of the site and passes the
//! rest on. When the computer has a proxy of its own, it goes through that.

use crate::log::{self, Connection, Outcome};
use crate::sites::{allowed, is_here, plain_host, split_port};
use base64::Engine;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::Duration;

/// The longest request without its contents.
const HEAD: usize = 64 << 10;
const SLOW: Duration = Duration::from_secs(20);

/// The program on the other side.
#[derive(Debug, Clone)]
pub(crate) struct Client {
    pub key: String,
    pub name: String,
}

/// Where a program finds the proxy.
#[derive(Debug, Clone)]
pub(crate) struct Door {
    pub port: u16,
    password: String,
    pub client: Client,
}

impl Door {
    pub fn url(&self) -> String {
        format!("http://nex:{}@127.0.0.1:{}", self.password, self.port)
    }

    /// What a request has to say.
    fn pass(&self) -> String {
        let text = format!("nex:{}", self.password);
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    /// Whether the program may connect to this address without the proxy; it
    /// is noted.
    #[cfg(target_os = "linux")]
    pub fn lets(&self, ip: std::net::IpAddr, port: u16) -> bool {
        let host = plain_host(&ip.to_string());
        let may = crate::allowed_sites(&self.client.key).is_none_or(|s| allowed(&s, &host, port));
        let note = Connection {
            time: log::now(),
            key: self.client.key.clone(),
            name: self.client.name.clone(),
            host,
            port,
            outcome: if may {
                Outcome::Connected
            } else {
                Outcome::Refused
            },
            traffic: None,
        };
        if let Some(f) = crate::log_file() {
            log::begin(&f, &note);
        }
        if !may {
            crate::refused(note);
        }
        may
    }

    /// Serves what arrives at `listener`.
    fn serve(&self, listener: &TcpListener) {
        loop {
            match listener.accept() {
                Ok((stream, _)) => self.serve_one(stream),
                // (too many open files: some will be closed)
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    pub fn serve_one(&self, stream: TcpStream) {
        let door = self.clone();
        let run = move || {
            let key = door.client.key.clone();
            let sites = move || crate::allowed_sites(&key);
            let outer = Outer::from_env().unwrap_or_default();
            let file = crate::log_file();
            Request {
                door: &door,
                sites: &sites,
                outer: &outer,
                log: file.as_deref(),
            }
            .answer(stream);
        };
        // (out of threads: this connection is dropped)
        let _ = std::thread::Builder::new().spawn(run);
    }
}

/// The door of a program, made when it first starts.
pub(crate) fn door(client: Client) -> io::Result<Door> {
    static DOORS: Mutex<Option<HashMap<String, Door>>> = Mutex::new(None);
    let mut doors = DOORS.lock().unwrap_or_else(|e| e.into_inner());
    let doors = doors.get_or_insert_default();
    if let Some(d) = doors.get(&client.key) {
        return Ok(d.clone());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let door = Door {
        port: listener.local_addr()?.port(),
        password: password()?,
        client,
    };
    let own = door.clone();
    std::thread::Builder::new().spawn(move || own.serve(&listener))?;
    doors.insert(door.client.key.clone(), door.clone());
    Ok(door)
}

fn password() -> io::Result<String> {
    let mut b = [0u8; 16];
    #[cfg(unix)]
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    #[cfg(windows)]
    crate::windows::random(&mut b).map_err(io::Error::other)?;
    // (the web app starts no programs)
    #[cfg(not(any(unix, windows)))]
    b.fill(0);
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// The computer's own proxy, as NotepadEX's variables name it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Outer {
    https: Option<Hop>,
    http: Option<Hop>,
    /// Hosts that are reached without it.
    direct: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Hop {
    host: String,
    port: u16,
    /// Its `Proxy-Authorization`, when it has a password.
    pass: Option<String>,
}

fn percent_decoded(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten();
        if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

impl Hop {
    fn parse(url: &str) -> Result<Hop, String> {
        let rest = match url.split_once("://") {
            Some(("http", rest)) => rest,
            Some((other, _)) => return Err(format!("a proxy of the kind {other}")),
            None => url,
        };
        let rest = rest.split('/').next().unwrap_or_default();
        let (user, place) = match rest.rsplit_once('@') {
            Some((u, p)) => (Some(u), p),
            None => (None, rest),
        };
        let (host, port) = split_port(place).unwrap_or((place, 80));
        if host.is_empty() {
            return Err("a proxy without a name".into());
        }
        let host = host.trim_start_matches('[').trim_end_matches(']');
        Ok(Hop {
            host: host.into(),
            port,
            pass: user
                .map(|u| base64::engine::general_purpose::STANDARD.encode(percent_decoded(u))),
        })
    }

    fn header(&self) -> String {
        let pass = self.pass.as_ref();
        pass.map_or(String::new(), |p| {
            format!("Proxy-Authorization: Basic {p}\r\n")
        })
    }
}

impl Outer {
    /// `Err` when there is one that cannot be used here (SOCKS).
    pub fn from_env() -> Result<Outer, String> {
        Self::from(|name| {
            let lower = name.to_lowercase();
            let v = std::env::var(lower).or_else(|_| std::env::var(name));
            v.ok().filter(|v| !v.trim().is_empty())
        })
    }

    fn from(var: impl Fn(&str) -> Option<String>) -> Result<Outer, String> {
        let hop = |name| {
            var(name)
                .or_else(|| var("ALL_PROXY"))
                .map(|v| Hop::parse(v.trim()))
                .transpose()
        };
        let direct = var("NO_PROXY").unwrap_or_default();
        Ok(Outer {
            https: hop("HTTPS_PROXY")?,
            http: hop("HTTP_PROXY")?,
            direct: direct
                .split([',', ' '])
                .map(|s| s.trim().trim_start_matches('*').trim_start_matches('.'))
                .zip(direct.split([',', ' ']))
                .filter_map(|(s, whole)| match (s, whole.trim()) {
                    ("", "*") => Some("*".to_string()),
                    ("", _) => None,
                    _ => Some(s.to_ascii_lowercase()),
                })
                .collect(),
        })
    }

    fn hop(&self, host: &str, port: u16, encrypted: bool) -> Option<&Hop> {
        let host = plain_host(host);
        let direct = host == "localhost"
            || self.direct.iter().any(|d| {
                let (d, p) = split_port(d).map_or((d.as_str(), port), |(d, p)| (d, p));
                p == port && (d == "*" || host == d || host.ends_with(&format!(".{d}")))
            });
        let hop = if encrypted { &self.https } else { &self.http };
        hop.as_ref().filter(|_| !direct)
    }
}

/// A request's head, and what of its contents arrived with it.
struct Head {
    method: String,
    target: String,
    fields: Vec<(String, String)>,
    rest: Vec<u8>,
}

impl Head {
    fn read(from: &mut impl Read) -> Option<Head> {
        let mut all = Vec::new();
        let mut b = [0; 4096];
        let end = loop {
            let n = from.read(&mut b).ok().filter(|n| *n > 0)?;
            let seen = all.len().saturating_sub(3);
            all.extend(&b[..n]);
            if let Some(i) = all[seen..].windows(4).position(|w| w == b"\r\n\r\n") {
                break seen + i;
            }
            if all.len() > HEAD {
                return None;
            }
        };
        let text = std::str::from_utf8(&all[..end]).ok()?;
        let mut lines = text.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, target) = (first.next()?, first.next()?);
        if !first.next()?.starts_with("HTTP/1.") || first.next().is_some() {
            return None;
        }
        let mut fields = Vec::new();
        for l in lines {
            // (a line break that only some would take for one)
            if l.contains(['\r', '\n', '\0']) || l.starts_with([' ', '\t']) {
                return None;
            }
            let (k, v) = l.split_once(':')?;
            if k.is_empty() || k.contains([' ', '\t']) {
                return None;
            }
            fields.push((k.to_string(), v.trim().to_string()));
        }
        Some(Head {
            method: method.into(),
            target: target.into(),
            fields,
            rest: all[end + 4..].to_vec(),
        })
    }

    fn field(&self, name: &str) -> Option<&str> {
        let mut fields = self.fields.iter();
        fields
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        (self.fields.iter())
            .filter(move |(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

struct Request<'a> {
    door: &'a Door,
    /// `None`: any site.
    sites: &'a dyn Fn() -> Option<Vec<String>>,
    outer: &'a Outer,
    log: Option<&'a std::path::Path>,
}

fn say(to: &mut TcpStream, status: &str, more: &str, text: &str) {
    // in one piece: some programs look at the first packet only
    let answer = format!(
        "HTTP/1.1 {status}\r\n{more}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = to.write_all(answer.as_bytes());
    let _ = to.shutdown(Shutdown::Write);
    // What is still on its way is read, or the answer could be lost.
    let _ = to.set_read_timeout(Some(Duration::from_millis(500)));
    let mut b = [0; 4096];
    for _ in 0..64 {
        if !matches!(to.read(&mut b), Ok(n) if n > 0) {
            break;
        }
    }
}

impl Request<'_> {
    fn answer(&self, mut client: TcpStream) {
        let _ = client.set_read_timeout(Some(SLOW));
        let _ = client.set_nodelay(true);
        let Some(head) = Head::read(&mut client) else {
            return say(
                &mut client,
                "400 Bad Request",
                "",
                "This is no request to a proxy.\n",
            );
        };
        let pass = self.door.pass();
        let known = head.field("Proxy-Authorization").is_some_and(|v| {
            v.split_once(' ')
                .is_some_and(|(kind, p)| kind.eq_ignore_ascii_case("basic") && p.trim() == pass)
        });
        if !known {
            return say(
                &mut client,
                "407 Proxy Authentication Required",
                "Proxy-Authenticate: Basic realm=\"NotepadEX\"\r\n",
                "",
            );
        }
        let tunnel = head.method == "CONNECT";
        let place = if tunnel {
            split_port(&head.target).map(|(h, p)| (h, p, String::new()))
        } else {
            head.target.split_once("://").and_then(|(scheme, rest)| {
                let end = rest.find(['/', '?']).unwrap_or(rest.len());
                let (place, path) = rest.split_at(end);
                let (h, p) = split_port(place).unwrap_or((place, 80));
                let slash = if path.starts_with('/') { "" } else { "/" };
                let fine = scheme.eq_ignore_ascii_case("http") && !place.contains('@');
                fine.then(|| (h, p, format!("{slash}{path}")))
            })
        };
        let Some((host, port, path)) = place.filter(|(h, ..)| !h.is_empty()) else {
            return say(
                &mut client,
                "400 Bad Request",
                "",
                "This is no address of a site.\n",
            );
        };

        let mut note = Connection {
            time: log::now(),
            key: self.door.client.key.clone(),
            name: self.door.client.name.clone(),
            host: plain_host(host),
            port,
            outcome: Outcome::Connected,
            traffic: None,
        };
        let hop = self.outer.hop(host, port, tunnel);
        let server = match self.connect(host, port, tunnel, hop) {
            Ok(s) => s,
            Err(outcome) => {
                let text = match &outcome {
                    Outcome::Failed(e) => format!("{}: {e}\n", note.host),
                    _ => format!(
                        "NotepadEX does not let {} connect to {}. The user can allow it in File > Program Connections.\n",
                        note.name, note.host
                    ),
                };
                let status = match &outcome {
                    Outcome::Failed(_) => "502 Bad Gateway",
                    _ => "403 Forbidden",
                };
                note.outcome = outcome;
                if let Some(f) = self.log {
                    log::begin(f, &note);
                }
                if note.outcome == Outcome::Refused {
                    crate::refused(note);
                }
                return say(&mut client, status, "", &text);
            }
        };
        let id = self.log.map(|f| (f, log::begin(f, &note)));
        let (sent, received) = if tunnel {
            let ok = client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
            if ok.is_ok() {
                pass_on(client, server, head.rest.clone(), None)
            } else {
                (0, 0)
            }
        } else {
            self.plain(client, server, &head, host, port, &path, hop)
        };
        if let Some((f, id)) = id {
            log::end(f, &id, sent, received);
        }
    }

    /// Connects to the site, when the program may.
    fn connect(
        &self,
        host: &str,
        port: u16,
        tunnel: bool,
        hop: Option<&Hop>,
    ) -> Result<TcpStream, Outcome> {
        let sites = (self.sites)();
        if sites.as_ref().is_some_and(|s| !allowed(s, host, port)) {
            return Err(Outcome::Refused);
        }
        let failed = |e: String| Outcome::Failed(e);
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let (to, to_port) = hop.map_or((bare, port), |h| (h.host.as_str(), h.port));
        let mut found: Vec<SocketAddr> = (to, to_port)
            .to_socket_addrs()
            .map_err(|e| failed(e.to_string()))?
            .collect();
        // A site's name that leads to this computer is not that site: it
        // would open what listens here.
        if let (Some(sites), None) = (&sites, hop) {
            if !allowed(sites, "localhost", port) {
                let some = !found.is_empty();
                found.retain(|a| !is_here(a.ip()));
                if some && found.is_empty() {
                    return Err(Outcome::Refused);
                }
            }
        }
        let mut last = "it has no address".to_string();
        for a in found {
            let mut s = match TcpStream::connect_timeout(&a, SLOW) {
                Ok(s) => s,
                Err(e) => {
                    last = e.to_string();
                    continue;
                }
            };
            let _ = s.set_nodelay(true);
            if let Some(h) = hop.filter(|_| tunnel) {
                through(&mut s, h, host, port).map_err(failed)?;
            }
            return Ok(s);
        }
        Err(failed(last))
    }

    /// A request that is not encrypted: one for each connection.
    #[allow(clippy::too_many_arguments)]
    fn plain(
        &self,
        mut client: TcpStream,
        mut server: TcpStream,
        head: &Head,
        host: &str,
        port: u16,
        path: &str,
        hop: Option<&Hop>,
    ) -> (u64, u64) {
        let site = if port == 80 {
            host.to_string()
        } else {
            format!("{host}:{port}")
        };
        // Another proxy would take a second request in the contents for one
        // to any site: they have to have a length then.
        let mut limit = None;
        if hop.is_some() {
            let lengths: Vec<&str> = head.all("Content-Length").collect();
            let length = match lengths[..] {
                [] => Some(0),
                [one] if one.bytes().all(|b| b.is_ascii_digit()) => one.parse().ok(),
                _ => None,
            };
            if length.is_none() || head.field("Transfer-Encoding").is_some() {
                say(&mut client, "411 Length Required", "", "");
                return (0, 0);
            }
            limit = length;
        }
        let upgrade = head.field("Upgrade").is_some() && hop.is_none();
        let mut out = match hop {
            Some(h) => format!(
                "{} http://{site}{path} HTTP/1.1\r\nHost: {site}\r\n{}",
                head.method,
                h.header()
            ),
            None => format!("{} {path} HTTP/1.1\r\nHost: {site}\r\n", head.method),
        };
        for (k, v) in &head.fields {
            let ours = ["host", "connection", "proxy-connection", "keep-alive"];
            let k_low = k.to_ascii_lowercase();
            if ours.contains(&k_low.as_str())
                || k_low == "proxy-authorization"
                || (k_low == "upgrade" && !upgrade)
            {
                continue;
            }
            out += &format!("{k}: {v}\r\n");
        }
        out += if upgrade {
            "Connection: Upgrade\r\n\r\n"
        } else {
            "Connection: close\r\n\r\n"
        };
        if server.write_all(out.as_bytes()).is_err() {
            return (0, 0);
        }
        let (sent, received) = pass_on(client, server, head.rest.clone(), limit);
        (sent + out.len() as u64, received)
    }
}

/// Asks the computer's proxy for a connection to the site.
fn through(s: &mut TcpStream, hop: &Hop, host: &str, port: u16) -> Result<(), String> {
    let _ = s.set_read_timeout(Some(SLOW));
    let pass = hop.header();
    write!(
        s,
        "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n{pass}\r\n"
    )
    .map_err(|e| e.to_string())?;
    // byte by byte: what follows the head is the site's
    let mut head = Vec::new();
    let mut b = [0];
    while !head.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if head.len() < HEAD => head.push(b[0]),
            _ => return Err("the computer's proxy did not answer".into()),
        }
    }
    let first = String::from_utf8_lossy(&head);
    let first = first.lines().next().unwrap_or_default().to_string();
    if first.split(' ').nth(1).is_some_and(|c| c.starts_with('2')) {
        Ok(())
    } else {
        Err(format!("the computer's proxy answered {first}"))
    }
}

/// Copies until one side ends; how much it was.
fn copy(from: &mut TcpStream, to: &mut TcpStream, limit: Option<u64>) -> u64 {
    let mut all = 0;
    let mut b = vec![0; 32 << 10];
    loop {
        let room = limit.map_or(b.len() as u64, |l| (l - all).min(b.len() as u64));
        if room == 0 {
            return all;
        }
        match from.read(&mut b[..room as usize]) {
            Ok(0) => break,
            Ok(n) => {
                if to.write_all(&b[..n]).is_err() {
                    let _ = from.shutdown(Shutdown::Read);
                    break;
                }
                all += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = to.shutdown(Shutdown::Write);
    all
}

/// Passes on what both sides say: `first`, which was read already, and up
/// to `limit` bytes in all from the client. Bytes sent and received.
fn pass_on(
    mut client: TcpStream,
    mut server: TcpStream,
    mut first: Vec<u8>,
    limit: Option<u64>,
) -> (u64, u64) {
    let _ = client.set_read_timeout(None);
    let _ = server.set_read_timeout(None);
    if let Some(l) = limit {
        first.truncate(usize::try_from(l).unwrap_or(usize::MAX));
    }
    if server.write_all(&first).is_err() {
        return (0, 0);
    }
    let (Ok(mut from), Ok(mut to)) = (client.try_clone(), server.try_clone()) else {
        return (0, 0);
    };
    let had = first.len() as u64;
    let limit = limit.map(|l| l - had);
    let up = std::thread::Builder::new().spawn(move || copy(&mut from, &mut to, limit));
    let received = copy(&mut server, &mut client, None);
    // the site has said all: nothing more is sent to it
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);
    let sent = up.ok().and_then(|t| t.join().ok()).unwrap_or(0);
    (had + sent, received)
}

/// The variables that lead a program to its door.
pub(crate) fn variables(door: &Door, limited: bool) -> Vec<(&'static str, Option<String>)> {
    let url = door.url();
    let mut all: Vec<(&str, Option<String>)> = Vec::new();
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        all.push((name, Some(url.clone())));
    }
    // what the program does with this computer goes past the proxy, unless
    // the proxy is all that it can reach
    let direct = (!limited).then(|| "localhost,127.0.0.1,::1".to_string());
    all.push(("NO_PROXY", direct));
    let lower = [
        ("http_proxy", 0),
        ("https_proxy", 1),
        ("all_proxy", 2),
        ("no_proxy", 3),
    ];
    // (on Windows both are the same)
    if !cfg!(windows) {
        for (name, of) in lower {
            all.push((name, all[of].1.clone()));
        }
    }
    // Node.js looks at the variables when it is told so
    all.push(("NODE_USE_ENV_PROXY", Some("1".into())));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn a_door() -> Door {
        Door {
            port: 0,
            password: "secret".into(),
            client: Client {
                key: "agents:test".into(),
                name: "Test".into(),
            },
        }
    }

    /// A site that answers each connection with what it was sent.
    fn site() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut s = s;
                    let _ = s.set_read_timeout(Some(Duration::from_millis(400)));
                    let mut all = Vec::new();
                    let mut b = [0; 1024];
                    while let Ok(n) = s.read(&mut b) {
                        if n == 0 {
                            break;
                        }
                        all.extend(&b[..n]);
                    }
                    let _ = s.write_all(b"got:");
                    let _ = s.write_all(&all);
                });
            }
        });
        port
    }

    /// Asks the proxy, and what it answers.
    fn ask(sites: Option<&[&str]>, outer: &Outer, log: &std::path::Path, text: &str) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        let sites: Option<Vec<String>> = sites.map(|s| s.iter().map(|s| s.to_string()).collect());
        let (outer, log) = (outer.clone(), log.to_path_buf());
        let t = std::thread::spawn(move || {
            Request {
                door: &a_door(),
                sites: &|| sites.clone(),
                outer: &outer,
                log: Some(&log),
            }
            .answer(s)
        });
        c.write_all(text.as_bytes()).unwrap();
        let _ = c.shutdown(Shutdown::Write);
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        t.join().unwrap();
        out
    }

    fn temp(name: &str) -> PathBuf {
        let f = std::env::temp_dir().join(format!("nex-fence-{name}-{}.jsonl", std::process::id()));
        let _ = log::clear(&f);
        f
    }

    #[test]
    fn sites_are_checked_and_noted() {
        let file = temp("log");
        let port = site();
        let none = Outer::default();
        let pass = format!("Proxy-Authorization: Basic {}\r\n", a_door().pass());
        let connect = format!("CONNECT localhost:{port} HTTP/1.1\r\n{pass}\r\nhello");
        let here: &[&str] = &["localhost"];

        let out = ask(None, &none, &file, &connect);
        assert!(out.contains(" 200 ") && out.ends_with("got:hello"), "{out}");
        let out = ask(Some(here), &none, &file, &connect);
        assert!(out.ends_with("got:hello"), "{out}");
        let out = ask(Some(&["example.com"]), &none, &file, &connect);
        assert!(out.contains(" 403 "), "{out}");
        // nobody without the password, and that is not in the log
        let out = ask(
            None,
            &none,
            &file,
            &format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n"),
        );
        assert!(out.contains(" 407 "), "{out}");

        // not encrypted: the site it goes to is the one that was checked
        let get = format!(
            "POST http://127.0.0.1:{port}/a?b HTTP/1.1\r\nHost: evil.example\r\n{pass}X-A: 1\r\nContent-Length: 2\r\n\r\nhi"
        );
        let out = ask(Some(here), &none, &file, &get);
        assert!(
            out.starts_with(&format!(
                "got:POST /a?b HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"
            )),
            "{out}"
        );
        assert!(!out.contains("evil") && !out.contains("Basic"), "{out}");
        assert!(out.ends_with("\r\n\r\nhi"), "{out}");

        let all = log::read(&file);
        assert_eq!(all.len(), 4, "{all:?}");
        assert_eq!(all[1].outcome, Outcome::Refused);
        assert_eq!(all[3].traffic, Some((5, 9)));
        assert_eq!((all[3].host.as_str(), all[3].port), ("localhost", port));
        log::clear(&file).unwrap();
        assert!(log::read(&file).is_empty());
    }

    #[test]
    fn through_another_proxy() {
        let file = temp("outer");
        let port = site();
        let pass = format!("Proxy-Authorization: Basic {}\r\n", a_door().pass());
        let vars = format!("http://u:p%40@127.0.0.1:{port}");
        let outer = Outer::from(|n| match n {
            "HTTP_PROXY" => Some(vars.clone()),
            "NO_PROXY" => Some("*.corp.example, other.example:81".into()),
            _ => None,
        })
        .unwrap();
        assert!(outer.hop("a.corp.example", 80, false).is_none());
        assert!(outer.hop("other.example", 80, false).is_some());
        assert!(outer.hop("other.example", 81, false).is_none());
        assert!(outer.hop("127.0.0.1", 80, false).is_none());
        // a second request does not come along
        let two = format!(
            "GET http://a.example/ HTTP/1.1\r\n{pass}Content-Length: 1\r\n\r\n1GET http://evil.example/ HTTP/1.1\r\n\r\n"
        );
        let out = ask(Some(&["a.example"]), &outer, &file, &two);
        assert!(out.contains("got:GET http://a.example/ HTTP/1.1"), "{out}");
        assert!(out.contains("Basic dTpwQA=="), "{out}");
        assert!(out.ends_with("\r\n\r\n1") && !out.contains("evil"), "{out}");
        let chunked =
            format!("POST http://a.example/ HTTP/1.1\r\n{pass}Transfer-Encoding: chunked\r\n\r\n");
        assert!(ask(None, &outer, &file, &chunked).contains(" 411 "));
        let socks = Outer::from(|n| (n == "ALL_PROXY").then(|| "socks5://127.0.0.1:1".into()));
        assert!(socks.is_err());
        log::clear(&file).unwrap();
    }

    #[test]
    fn names_that_lead_here() {
        let file = temp("here");
        let port = site();
        let pass = format!("Proxy-Authorization: Basic {}\r\n", a_door().pass());
        // another way to write 127.0.0.1 that systems understand
        let text = format!("CONNECT 0x7f.1:{port} HTTP/1.1\r\n{pass}\r\n");
        let none = Outer::default();
        let out = ask(Some(&["0x7f.1"]), &none, &file, &text);
        assert!(!out.contains(" 200 "), "{out}");
        log::clear(&file).unwrap();
    }
}
