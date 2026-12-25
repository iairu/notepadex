//! The Streamable HTTP transport of MCP, as much of it as a local server
//! needs: one endpoint (`/mcp`) that takes JSON-RPC by POST and answers
//! with JSON. There is no event stream (GET answers 405), which the
//! protocol allows for a server that never calls the client.
//!
//! It listens on 127.0.0.1 only, and refuses requests whose Host or
//! Origin is not this computer, so that web pages cannot reach it
//! (DNS rebinding). Other programs of this computer are refused unless they
//! send the server's key, as `Authorization: Bearer <key>` ([`super::key`]).

use super::protocol::{self, Call, Window};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// The largest request taken.
const MAX_BODY: usize = 64 << 20;

/// A running server; dropping it stops it.
pub struct Server {
    stop: Arc<AtomicBool>,
}

impl Server {
    pub fn start(
        port: u16,
        calls: mpsc::Sender<Call>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> std::io::Result<Server> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let window = Arc::new(Window { calls, wake });
        std::thread::Builder::new()
            .name("mcp-server".into())
            .spawn(move || accept(listener, &stopped, &window))?;
        Ok(Server { stop })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn accept(listener: TcpListener, stop: &AtomicBool, window: &Arc<Window>) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let window = window.clone();
                let _ = std::thread::Builder::new()
                    .name("mcp-request".into())
                    .spawn(move || {
                        let _ = serve(stream, &window);
                    });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// A request as read from the connection.
#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Reads one request; None when the connection closed first.
pub fn read_request(reader: &mut impl BufRead) -> std::io::Result<Option<Request>> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let mut req = Request {
        method: parts.next().unwrap_or_default().to_string(),
        path: parts.next().unwrap_or_default().to_string(),
        ..Default::default()
    };
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((n, v)) = l.split_once(':') {
            req.headers
                .push((n.trim().to_string(), v.trim().to_string()));
        }
        if req.headers.len() > 100 {
            return Err(std::io::Error::other("too many headers"));
        }
    }
    let len: usize = req
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if len > MAX_BODY {
        return Err(std::io::Error::other("request too large"));
    }
    req.body = vec![0; len];
    reader.read_exact(&mut req.body)?;
    Ok(Some(req))
}

/// Whether a Host or Origin names this computer.
pub(crate) fn local(host_or_origin: &str) -> bool {
    let rest = host_or_origin
        .strip_prefix("http://")
        .or_else(|| host_or_origin.strip_prefix("https://"))
        .unwrap_or(host_or_origin);
    let host = if let Some(v6) = rest.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        rest.split([':', '/']).next().unwrap_or_default()
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

/// What a program without the right key is told. Assistants show it, or
/// write it to their log.
const NO_KEY: &str = "NotepadEX needs its key: copy the setup of this assistant again in NotepadEX, Settings > Preferences > MCP Server (or Integrations), and replace the old one with it.";

/// The status, content type and body of the answer to a request. `key` is
/// what it must have sent.
pub fn respond(
    window: &Window,
    req: &Request,
    key: &Result<String, String>,
) -> (u16, &'static str, Vec<u8>) {
    let forbidden =
        !req.header("host").is_some_and(local) || req.header("origin").is_some_and(|o| !local(o));
    if forbidden {
        return (403, "text/plain", b"Forbidden".to_vec());
    }
    let path = req.path.split('?').next().unwrap_or_default();
    if path != "/mcp" && path != "/" {
        return (
            404,
            "text/plain",
            b"Not found; the MCP endpoint is /mcp".to_vec(),
        );
    }
    let key = match key {
        Ok(key) => key,
        Err(e) => return (503, "text/plain", e.clone().into_bytes()),
    };
    let sent = (req.header("authorization"))
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, k)| k.trim());
    if key.is_empty() || !sent.is_some_and(|k| super::key::same(k, key)) {
        super::REFUSED.store(true, Ordering::Relaxed);
        (window.wake)();
        return (401, "text/plain", NO_KEY.into());
    }
    match req.method.as_str() {
        "POST" => match protocol::handle_body(window, &req.body) {
            Some(answer) => (
                200,
                "application/json",
                serde_json::to_vec(&answer).unwrap_or_default(),
            ),
            None => (202, "text/plain", Vec::new()),
        },
        _ => (405, "text/plain", b"Method not allowed".to_vec()),
    }
}

fn serve(stream: TcpStream, window: &Window) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    // keep-alive: one request after the other until the client closes
    while let Some(req) = read_request(&mut reader)? {
        let (status, kind, body) = respond(window, &req, &super::key::get());
        let reason = match status {
            200 => "OK",
            202 => "Accepted",
            401 => "Unauthorized",
            403 => "Forbidden",
            503 => "Service Unavailable",
            404 => "Not Found",
            _ => "Method Not Allowed",
        };
        let close = req
            .header("connection")
            .is_some_and(|c| c.eq_ignore_ascii_case("close"));
        let mut head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n",
            body.len()
        );
        if status == 405 {
            head.push_str("Allow: POST\r\n");
        }
        if status == 401 {
            head.push_str("WWW-Authenticate: Bearer\r\n");
        }
        if close {
            head.push_str("Connection: close\r\n");
        }
        head.push_str("\r\n");
        let mut answer = head.into_bytes();
        answer.extend(body);
        writer.write_all(&answer)?;
        if close {
            return hang_up(reader);
        }
    }
    Ok(())
}

/// Closes a connection once the client has the answer. Closed at once, it
/// is reset when anything the client sent was not read yet, and Windows
/// then drops an answer that is still on its way.
pub fn hang_up(mut reader: BufReader<TcpStream>) -> std::io::Result<()> {
    let stream = reader.get_ref();
    stream.shutdown(Shutdown::Write)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    // (no more than a request: a client may go on sending for ever)
    std::io::copy(
        &mut reader.by_ref().take(MAX_BODY as u64),
        &mut std::io::sink(),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn window() -> Window {
        let (tx, rx) = mpsc::channel::<Call>();
        std::thread::spawn(move || {
            for call in rx {
                let _ = call.reply.send(Ok(format!("ran {}", call.name)));
            }
        });
        Window {
            calls: tx,
            wake: Arc::new(|| {}),
        }
    }

    fn key() -> Result<String, String> {
        Ok("k3y".into())
    }

    fn post(body: &str, extra: &str) -> Request {
        let raw = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:39217\r\nAuthorization: Bearer k3y\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        read_request(&mut raw.as_bytes()).unwrap().unwrap()
    }

    #[test]
    fn reads_a_request() {
        let req = post("{}", "Accept: application/json\r\n");
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/mcp");
        assert_eq!(req.header("accept"), Some("application/json"));
        assert_eq!(req.body, b"{}");
    }

    #[test]
    fn answers_requests_and_accepts_notifications() {
        let w = window();
        let (status, kind, body) = respond(
            &w,
            &post(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#, ""),
            &key(),
        );
        assert_eq!((status, kind), (200, "application/json"));
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["id"], 1);
        let (status, _, _) = respond(
            &w,
            &post(
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                "",
            ),
            &key(),
        );
        assert_eq!(status, 202);
    }

    #[test]
    fn refuses_web_pages_and_other_hosts() {
        let w = window();
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        assert_eq!(
            respond(&w, &post(ping, "Origin: https://evil.example\r\n"), &key()).0,
            403
        );
        assert_eq!(
            respond(&w, &post(ping, "Origin: http://localhost:3000\r\n"), &key()).0,
            200
        );
        let mut req = post(ping, "");
        req.headers[0].1 = "attacker.example:39217".into();
        assert_eq!(respond(&w, &req, &key()).0, 403);
        req.headers[0].1 = "[::1]:39217".into();
        assert_eq!(respond(&w, &req, &key()).0, 200);
        req.method = "GET".into();
        assert_eq!(respond(&w, &req, &key()).0, 405);
    }

    #[test]
    fn refuses_programs_without_the_key() {
        let w = window();
        let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        for sent in [None, Some("Bearer nope"), Some("Bearer "), Some("k3y")] {
            let mut req = post(list, "");
            req.headers.retain(|(n, _)| n != "Authorization");
            if let Some(sent) = sent {
                req.headers.push(("Authorization".into(), sent.into()));
            }
            let (status, _, body) = respond(&w, &req, &key());
            assert_eq!(status, 401, "{sent:?}");
            assert_eq!(body, NO_KEY.as_bytes());
        }
        // no key at all lets nobody in
        let mut req = post(list, "");
        assert_eq!(respond(&w, &req, &Err("locked".into())).0, 503);
        req.headers.retain(|(n, _)| n != "Authorization");
        req.headers.push(("Authorization".into(), "Bearer ".into()));
        assert_eq!(respond(&w, &req, &Ok(String::new())).0, 401);
    }

    #[test]
    fn serves_over_tcp() {
        let (tx, rx) = mpsc::channel::<Call>();
        std::thread::spawn(move || {
            for call in rx {
                let _ = call.reply.send(Ok("done".into()));
            }
        });
        // a free port
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let server = Server::start(port, tx, Arc::new(|| {})).unwrap();
        let body =
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"list_documents"}}"#;
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer test-key\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.contains(r#""text":"done""#), "{answer}");
        drop(server);
    }
}
