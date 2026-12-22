//! Sends the requests of the HTTP client (crate::http_client): on a
//! thread of their own on the desktop, with `fetch` in the web app.

use nex_http::{Prepared, Response};

pub type Outcome = Result<Response, String>;

/// A request on its way.
pub struct Call {
    #[cfg(not(target_arch = "wasm32"))]
    rx: std::sync::mpsc::Receiver<Outcome>,
    #[cfg(not(target_arch = "wasm32"))]
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(target_arch = "wasm32")]
    got: std::rc::Rc<std::cell::RefCell<Option<Outcome>>>,
    #[cfg(target_arch = "wasm32")]
    call: wasm_bindgen::JsValue,
}

/// How long a request may take unless it says (`# @timeout`), in seconds.
const TIMEOUT: f32 = 120.0;

#[cfg(not(target_arch = "wasm32"))]
pub use native::Client;
#[cfg(target_arch = "wasm32")]
pub use web::Client;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use std::io::Read;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use url::Url;

    /// The most of a body that is kept.
    const MAX_BODY: usize = 50 * 1024 * 1024;
    const MAX_REDIRECTS: usize = 10;

    /// The connections and the cookies, kept while NotepadEX runs.
    #[derive(Clone)]
    pub struct Client {
        /// Through the proxy of the environment, if there is one.
        outside: ureq::Agent,
        /// This computer, and the hosts of `NO_PROXY`.
        direct: ureq::Agent,
    }

    impl Default for Client {
        fn default() -> Client {
            let agent = |proxy: bool| {
                ureq::AgentBuilder::new()
                    .timeout_connect(Duration::from_secs(30))
                    .redirects(0)
                    .user_agent("NotepadEX")
                    .try_proxy_from_env(proxy)
                    .build()
            };
            Client {
                outside: agent(true),
                direct: agent(false),
            }
        }
    }

    impl Client {
        fn agent(&self, url: &Url) -> &ureq::Agent {
            let list = std::env::var("NO_PROXY")
                .or_else(|_| std::env::var("no_proxy"))
                .unwrap_or_default();
            if is_direct(url, &list) {
                &self.direct
            } else {
                &self.outside
            }
        }

        pub fn send(&self, p: Prepared, wake: impl Fn() + Send + 'static) -> Call {
            // without the cookie jar: an empty one
            let client = if p.no_cookies {
                Client::default()
            } else {
                self.clone()
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let stop = cancelled.clone();
            std::thread::spawn(move || {
                let _ = tx.send(client.exchange(p, &stop));
                wake();
            });
            Call { rx, cancelled }
        }

        fn exchange(&self, p: Prepared, stop: &AtomicBool) -> Outcome {
            let start = Instant::now();
            let limit =
                Duration::from_secs_f32(p.timeout.unwrap_or(TIMEOUT).clamp(0.001, 86_400.0));
            let mut url = Url::parse(&p.url).map_err(|e| format!("{}: {e}", p.url))?;
            let mut method = p.method;
            let mut headers = joined(p.headers);
            let mut body = p.body;
            let mut redirects = Vec::new();
            loop {
                let left = limit
                    .checked_sub(start.elapsed())
                    .filter(|d| !d.is_zero())
                    .ok_or_else(|| late(limit))?;
                let mut call = self
                    .agent(&url)
                    .request(&method, url.as_str())
                    .timeout(left);
                for (n, v) in &headers {
                    call = call.set(n, v);
                }
                let sent =
                    if body.is_empty() && !matches!(method.as_str(), "POST" | "PUT" | "PATCH") {
                        call.call()
                    } else {
                        call.send_bytes(&body)
                    };
                let resp = match sent {
                    Ok(r) | Err(ureq::Error::Status(_, r)) => r,
                    Err(e) => {
                        return Err(if start.elapsed() >= limit {
                            late(limit)
                        } else {
                            reason(e, &url)
                        })
                    }
                };
                let status = resp.status();
                let next = resp
                    .header("location")
                    .filter(|_| !p.no_redirect && matches!(status, 301 | 302 | 303 | 307 | 308))
                    .and_then(|l| url.join(l).ok())
                    .filter(|u| matches!(u.scheme(), "http" | "https"));
                let Some(next) = next else {
                    return Ok(read(resp, stop, start, redirects, &url));
                };
                if redirects.len() >= MAX_REDIRECTS {
                    return Err(format!(
                        "The server redirected more than {MAX_REDIRECTS} times."
                    ));
                }
                if stop.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                redirects.push((status, next.to_string()));
                // as browsers do: the body goes along only with 307 and 308
                if status == 303 && method != "HEAD"
                    || matches!(status, 301 | 302) && method == "POST"
                {
                    method = "GET".into();
                    body.clear();
                    headers.retain(|(n, _)| !n.to_ascii_lowercase().starts_with("content-"));
                }
                headers.retain(|(n, _)| {
                    !n.eq_ignore_ascii_case("host")
                        // secrets are for the server they were written for
                        && (next.origin() == url.origin()
                            || !nex_http::prepare::is_secret_header(n))
                });
                url = next;
            }
        }
    }

    /// Whether an address is reached without the proxy: this computer,
    /// or a host of the `NO_PROXY` list.
    fn is_direct(url: &Url, list: &str) -> bool {
        let local = match url.host() {
            Some(url::Host::Domain(d)) => d == "localhost" || d.ends_with(".localhost"),
            Some(url::Host::Ipv4(a)) => a.is_loopback(),
            Some(url::Host::Ipv6(a)) => a.is_loopback(),
            None => false,
        };
        let host = url.host_str().unwrap_or("");
        local
            || list.split(',').map(str::trim).any(|n| {
                let n = n.trim_start_matches('*').trim_start_matches('.');
                !n.is_empty()
                    && host
                        .strip_suffix(n)
                        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
            })
            || list.trim() == "*"
    }

    /// One line for each header: ureq keeps the last of two with the same
    /// name, HTTP says to join them.
    fn joined(headers: Vec<(String, String)>) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for (n, v) in headers {
            match out.iter_mut().find(|(o, _)| o.eq_ignore_ascii_case(&n)) {
                Some((_, old)) => {
                    let between = if n.eq_ignore_ascii_case("cookie") {
                        "; "
                    } else {
                        ", "
                    };
                    old.push_str(between);
                    old.push_str(&v);
                }
                None => out.push((n, v)),
            }
        }
        out
    }

    fn late(limit: Duration) -> String {
        format!(
            "No complete answer within {} s (# @timeout sets how long to wait).",
            limit.as_secs_f32()
        )
    }

    fn reason(e: ureq::Error, url: &Url) -> String {
        let host = url.host_str().unwrap_or("the server");
        match &e {
            ureq::Error::Transport(t) => match t.kind() {
                ureq::ErrorKind::Dns => format!("The host {host} was not found."),
                ureq::ErrorKind::ConnectionFailed => {
                    format!(
                        "Cannot connect to {host}: {}",
                        t.message().unwrap_or("no answer")
                    )
                }
                kind => match t.message() {
                    Some(m) => format!("{kind}: {m}"),
                    None => kind.to_string(),
                },
            },
            _ => e.to_string(),
        }
    }

    fn read(
        resp: ureq::Response,
        stop: &AtomicBool,
        start: Instant,
        redirects: Vec<(u16, String)>,
        url: &Url,
    ) -> Response {
        let mut out = Response {
            status: resp.status(),
            reason: resp.status_text().to_string(),
            version: resp.http_version().to_string(),
            url: url.to_string(),
            redirects,
            ..Default::default()
        };
        let mut names = resp.headers_names();
        let mut seen = std::collections::HashSet::new();
        names.retain(|n| seen.insert(n.to_ascii_lowercase()));
        for n in names {
            for v in resp.all(&n) {
                out.headers.push((n.clone(), v.to_string()));
            }
        }
        let mut reader = resp.into_reader();
        let mut buf = vec![0; 64 * 1024];
        loop {
            if stop.load(Ordering::Relaxed) || out.body.len() >= MAX_BODY {
                out.truncated = true;
                break;
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.body.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                // what arrived is shown (a stream that never ends)
                Err(_) => {
                    out.truncated = true;
                    break;
                }
            }
        }
        out.millis = start.elapsed().as_millis() as u64;
        out
    }

    impl Call {
        /// The outcome, once.
        pub fn poll(&self) -> Option<Outcome> {
            use std::sync::mpsc::TryRecvError;
            match self.rx.try_recv() {
                Ok(o) => Some(o),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("The request failed.".into())),
            }
        }

        pub fn cancel(&self) {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        /// A server that answers each path; it sends back what it got.
        fn server() -> String {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let at = format!("http://{}", l.local_addr().unwrap());
            let other = at.replace("127.0.0.1", "localhost");
            std::thread::spawn(move || {
                for s in l.incoming() {
                    let mut s = s.unwrap();
                    let other = other.clone();
                    std::thread::spawn(move || {
                        let mut r = BufReader::new(s.try_clone().unwrap());
                        let mut head = String::new();
                        let mut len = 0;
                        loop {
                            let mut line = String::new();
                            if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                                break;
                            }
                            if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                                len = n.trim().parse().unwrap();
                            }
                            head.push_str(&line);
                        }
                        let mut body = vec![0; len];
                        r.read_exact(&mut body).unwrap();
                        let path = head.split(' ').nth(1).unwrap_or("").to_string();
                        let (status, extra) = match path.as_str() {
                            "/see-other" => ("303 See Other", "Location: /echo\r\n".to_string()),
                            "/away" => (
                                "307 Temporary Redirect",
                                format!("Location: {other}/echo\r\n"),
                            ),
                            "/loop" => ("302 Found", "Location: /loop\r\n".into()),
                            "/cookie" => (
                                "200 OK",
                                "Set-Cookie: a=1\r\nSet-Cookie: b=2\r\n".to_string(),
                            ),
                            "/slow" => {
                                std::thread::sleep(Duration::from_secs(3));
                                ("200 OK", String::new())
                            }
                            "/missing" => ("404 Not Found", String::new()),
                            _ => ("200 OK", String::new()),
                        };
                        let text = format!("{head}\n{}", String::from_utf8_lossy(&body));
                        let _ = write!(
                            s,
                            "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{text}",
                            text.len()
                        );
                    });
                }
            });
            at
        }

        fn post(url: String) -> Prepared {
            Prepared {
                method: "POST".into(),
                url,
                headers: vec![
                    ("Authorization".into(), "Bearer x".into()),
                    ("Content-Type".into(), "text/plain".into()),
                    ("X-Two".into(), "1".into()),
                    ("x-two".into(), "2".into()),
                ],
                body: b"hello".to_vec(),
                ..Default::default()
            }
        }

        fn send(c: &Client, p: Prepared) -> Outcome {
            c.exchange(p, &AtomicBool::new(false))
        }

        #[test]
        fn sends_and_follows_redirects() {
            let at = server();
            let c = Client::default();
            let r = send(&c, post(format!("{at}/echo"))).unwrap();
            let t = r.text();
            assert_eq!((r.status, r.reason.as_str()), (200, "OK"));
            assert!(
                t.starts_with("POST /echo HTTP/1.1") && t.ends_with("hello"),
                "{t}"
            );
            assert!(t.contains("1, 2") && t.contains("Bearer x") && t.contains("NotepadEX"));

            let r = send(&c, post(format!("{at}/missing"))).unwrap();
            assert_eq!(r.status, 404);

            // 303 becomes a GET without the body
            let r = send(&c, post(format!("{at}/see-other"))).unwrap();
            let t = r.text();
            assert!(t.starts_with("GET /echo") && !t.contains("hello"), "{t}");
            assert!(t.contains("Bearer x") && !t.to_lowercase().contains("content-type"));
            assert_eq!(r.redirects, [(303, format!("{at}/echo"))]);
            assert!(r.url.ends_with("/echo"));

            // 307 keeps it, but another host does not get the token
            let r = send(&c, post(format!("{at}/away"))).unwrap();
            let t = r.text();
            assert!(t.starts_with("POST /echo") && t.ends_with("hello"), "{t}");
            assert!(!t.contains("Bearer x"), "{t}");

            let mut p = post(format!("{at}/see-other"));
            p.no_redirect = true;
            assert_eq!(send(&c, p).unwrap().status, 303);
            assert!(send(&c, post(format!("{at}/loop")))
                .unwrap_err()
                .contains("redirected"));
        }

        #[test]
        fn cookies_timeouts_and_failures() {
            let at = server();
            let c = Client::default();
            let r = send(&c, post(format!("{at}/cookie"))).unwrap();
            assert_eq!(
                r.headers.iter().filter(|(n, _)| n == "set-cookie").count(),
                2
            );
            let t = send(&c, post(format!("{at}/echo"))).unwrap().text();
            assert!(t.contains("a=1") && t.contains("b=2"), "{t}");
            // a request that wants none
            let mut p = post(format!("{at}/echo"));
            p.no_cookies = true;
            let call = c.send(p, || {});
            let t = call.rx.recv().unwrap().unwrap().text();
            assert!(!t.contains("a=1"), "{t}");

            let mut p = post(format!("{at}/slow"));
            p.timeout = Some(0.3);
            assert!(send(&c, p).unwrap_err().contains("0.3 s"));
            // nothing listens there any more
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let gone = format!("http://{}", l.local_addr().unwrap());
            drop(l);
            assert!(send(&c, post(gone)).is_err());
        }

        #[test]
        fn the_proxy_is_not_for_this_computer() {
            let d = |u: &str, list: &str| is_direct(&Url::parse(u).unwrap(), list);
            assert!(d("http://localhost:3000/", ""));
            assert!(d("http://127.0.0.1/", "") && d("http://[::1]/", ""));
            assert!(!d("http://a.test/", ""));
            assert!(d("http://a.b.test/", "x.test, .b.test"));
            assert!(!d("http://ab.test/", "b.test"));
            assert!(d("http://a.test/", "*"));
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The browser keeps the connections and the cookies.
    #[derive(Clone, Default)]
    pub struct Client;

    impl Client {
        pub fn send(&self, p: Prepared, wake: impl Fn() + 'static) -> Call {
            let got: Rc<RefCell<Option<Outcome>>> = Default::default();
            let to = got.clone();
            let start = js_sys::Date::now();
            let headers = serde_json::to_string(&p.headers).unwrap_or_default();
            let timeout = p.timeout.unwrap_or(TIMEOUT);
            let body = (!p.body.is_empty()).then_some(p.body);
            let call = crate::platform::http_send(
                &p.method,
                &p.url,
                &headers,
                body,
                !p.no_redirect,
                f64::from(timeout) * 1000.0,
                move |status, reason, headers, url, body| {
                    *to.borrow_mut() = Some(if status == 0 {
                        Err(match reason.as_str() {
                            "timeout" => format!(
                                "No complete answer within {timeout} s (# @timeout sets how long to wait)."
                            ),
                            "redirect" => {
                                "The server redirects; the browser does not say where.".into()
                            }
                            e => format!(
                                "{e}\n\nIn the web app, a request only reaches servers that allow it (CORS). NotepadEX for the desktop has no such limit."
                            ),
                        })
                    } else {
                        Ok(Response {
                            status,
                            reason,
                            headers: serde_json::from_str(&headers).unwrap_or_default(),
                            url,
                            body,
                            millis: (js_sys::Date::now() - start).max(0.0) as u64,
                            ..Default::default()
                        })
                    });
                    wake();
                },
            );
            Call { got, call }
        }
    }

    impl Call {
        pub fn poll(&self) -> Option<Outcome> {
            self.got.borrow_mut().take()
        }

        pub fn cancel(&self) {
            crate::platform::http_cancel(&self.call);
        }
    }
}
