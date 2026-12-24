//! Sends the requests of the HTTP client (crate::http_client): with
//! reqwest on threads of their own on the desktop, with `fetch` and the
//! browser's WebSocket in the web app.

use nex_http::{Message, Prepared, Response};
use std::collections::VecDeque;

pub type Outcome = Result<Response, String>;

/// What a request on its way says.
enum Event {
    /// A WebSocket is open.
    Open,
    /// A message of a WebSocket or a gRPC stream.
    Message(Message),
    End(Box<Outcome>),
}

/// What is sent into an open WebSocket.
#[cfg(not(target_arch = "wasm32"))]
enum Command {
    Send(Vec<u8>),
    Close,
}

/// A request on its way.
pub struct Call {
    /// Whether a WebSocket is open.
    pub open: bool,
    /// The messages so far.
    pub messages: VecDeque<Message>,
    /// The size of them.
    bytes: usize,
    /// The first ones were dropped.
    pub dropped: bool,
    #[cfg(not(target_arch = "wasm32"))]
    rx: std::sync::mpsc::Receiver<Event>,
    #[cfg(not(target_arch = "wasm32"))]
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    #[cfg(not(target_arch = "wasm32"))]
    task: tokio::task::AbortHandle,
    #[cfg(target_arch = "wasm32")]
    got: std::rc::Rc<std::cell::RefCell<VecDeque<Event>>>,
    #[cfg(target_arch = "wasm32")]
    call: wasm_bindgen::JsValue,
    #[cfg(target_arch = "wasm32")]
    socket: Option<web::Socket>,
}

/// How long a request may take unless it says (`# @timeout`), in seconds.
const TIMEOUT: f32 = 120.0;
/// The most messages that are kept, and the most of a body.
const MAX_MESSAGES: usize = 10_000;
const MAX_BODY: usize = 50 * 1024 * 1024;

impl Call {
    fn keep(&mut self, m: Message) {
        self.bytes += m.data.len();
        self.messages.push_back(m);
        while self.messages.len() > MAX_MESSAGES || self.bytes > MAX_BODY && self.messages.len() > 1
        {
            if let Some(m) = self.messages.pop_front() {
                self.bytes -= m.data.len();
                self.dropped = true;
            }
        }
    }

    /// Takes in what came since the last time: the outcome, once.
    pub fn poll(&mut self) -> Option<Outcome> {
        while let Some(e) = self.next() {
            match e {
                Event::Open => self.open = true,
                Event::Message(m) => self.keep(m),
                Event::End(o) => {
                    let was_open = std::mem::take(&mut self.open);
                    let mut o = *o;
                    if let (true, Ok(r)) = (was_open, &mut o) {
                        // the answer is what the server said last
                        r.messages = std::mem::take(&mut self.messages).into();
                        r.truncated |= self.dropped;
                        if let Some(m) = r.messages.iter().rfind(|m| !m.sent) {
                            r.body = m.data.clone();
                        }
                    }
                    return Some(o);
                }
            }
        }
        None
    }
}

fn late(limit: f32) -> String {
    format!("No complete answer within {limit} s (# @timeout sets how long to wait).")
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::Client;
#[cfg(target_arch = "wasm32")]
pub use web::Client;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use bytes::Bytes;
    use futures_util::{SinkExt, StreamExt};
    use http_body_util::BodyExt;
    use nex_http::prepare::{Grpc, Kind, Step};
    use nex_http::{GrpcStatus, Version};
    use reqwest::cookie::Jar;
    use std::collections::HashMap;
    use std::error::Error as _;
    use std::sync::{mpsc, Arc, Mutex, OnceLock};
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
    use tokio::time::{timeout, timeout_at, Instant};
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
    use tokio_tungstenite::tungstenite::{self, handshake};
    use tokio_tungstenite::WebSocketStream;
    use url::Url;

    const MAX_REDIRECTS: usize = 10;
    /// How long a server may take to say goodbye.
    const GOODBYE: Duration = Duration::from_secs(3);

    /// Which connections a request may use.
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    struct Way {
        /// Not through the proxy of the environment: this computer, and
        /// the hosts of `NO_PROXY`.
        direct: bool,
        protocol: Protocol,
        cookies: bool,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum Protocol {
        Any,
        Http1,
        Http2,
    }

    /// The connections and the cookies, kept while NotepadEX runs.
    #[derive(Clone, Default)]
    pub struct Client {
        jar: Arc<Jar>,
        ways: Arc<Mutex<HashMap<Way, reqwest::Client>>>,
    }

    fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
        static RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
        RUNTIME
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("http-client")
                    .enable_all()
                    .build()
                    .ok()
            })
            .as_ref()
            .ok_or_else(|| "No thread for the request.".to_string())
    }

    /// Tells the panel what happens.
    struct Teller {
        tx: mpsc::Sender<Event>,
        wake: Box<dyn Fn() + Send + Sync>,
    }

    impl Teller {
        fn tell(&self, e: Event) {
            let _ = self.tx.send(e);
            (self.wake)();
        }
    }

    impl Client {
        pub fn send(&self, p: Prepared, wake: impl Fn() + Send + Sync + 'static) -> Call {
            let (tx, rx) = mpsc::channel();
            let (commands, orders) = tokio::sync::mpsc::unbounded_channel();
            let client = self.clone();
            let teller = Teller {
                tx,
                wake: Box::new(wake),
            };
            // the runtime starts with the first request
            let runtime = match runtime() {
                Ok(r) => r,
                Err(e) => panic!("{e}"),
            };
            let task = runtime.spawn(async move {
                let outcome = client.exchange(p, &teller, orders).await;
                teller.tell(Event::End(Box::new(outcome)));
            });
            Call {
                open: false,
                messages: VecDeque::new(),
                bytes: 0,
                dropped: false,
                rx,
                commands,
                task: task.abort_handle(),
            }
        }

        fn way(&self, way: Way) -> Result<reqwest::Client, String> {
            let mut ways = self.ways.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = ways.get(&way) {
                return Ok(c.clone());
            }
            let mut b = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .http1_title_case_headers()
                .user_agent("NotepadEX");
            if way.direct {
                b = b.no_proxy();
            }
            if way.cookies {
                b = b.cookie_provider(self.jar.clone());
            }
            b = match way.protocol {
                Protocol::Any => b,
                Protocol::Http1 => b.http1_only(),
                Protocol::Http2 => b.http2_prior_knowledge(),
            };
            let c = b.build().map_err(|e| said(&e))?;
            ways.insert(way, c.clone());
            Ok(c)
        }

        async fn exchange(
            &self,
            p: Prepared,
            teller: &Teller,
            orders: UnboundedReceiver<Command>,
        ) -> Outcome {
            match p.kind.clone() {
                Kind::Http => self.http(p).await,
                Kind::WebSocket => self.socket(p, teller, orders).await,
                Kind::Grpc(g) => self.grpc(p, g, teller).await,
            }
        }

        /// Sends one request: no redirects.
        async fn one(
            &self,
            version: Protocol,
            cookies: bool,
            method: &str,
            url: &Url,
            headers: &[(String, String)],
            body: Option<reqwest::Body>,
        ) -> Result<reqwest::Response, String> {
            let list = std::env::var("NO_PROXY")
                .or_else(|_| std::env::var("no_proxy"))
                .unwrap_or_default();
            let client = self.way(Way {
                direct: is_direct(url, &list),
                protocol: version,
                cookies,
            })?;
            let method = reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| format!("\"{method}\" is not a method."))?;
            let mut map = http::HeaderMap::new();
            for (n, v) in headers {
                let name = http::HeaderName::from_bytes(n.as_bytes())
                    .map_err(|_| format!("\"{n}\" is not the name of a header."))?;
                let value = http::HeaderValue::from_bytes(v.as_bytes())
                    .map_err(|_| format!("The value of the header {n} cannot be sent."))?;
                map.append(name, value);
            }
            let mut call = client.request(method, url.clone()).headers(map);
            if let Some(b) = body {
                call = call.body(b);
            }
            call.send().await.map_err(|e| reason(&e, url))
        }

        async fn http(&self, p: Prepared) -> Outcome {
            let start = Instant::now();
            let limit = limit(&p);
            let end = start + limit;
            let mut url = Url::parse(&p.url).map_err(|e| format!("{}: {e}", p.url))?;
            let version = match p.version {
                Version::Any => Protocol::Any,
                Version::Http1 => Protocol::Http1,
                Version::Http2 => Protocol::Http2,
            };
            let mut method = p.method;
            let mut headers = joined(p.headers);
            let mut body = Bytes::from(p.body);
            let mut redirects = Vec::new();
            loop {
                let mut sent = headers.clone();
                let with_body = !body.is_empty();
                if !with_body && matches!(method.as_str(), "POST" | "PUT" | "PATCH") {
                    sent.push(("Content-Length".into(), "0".into()));
                }
                let one = self.one(
                    version,
                    !p.no_cookies,
                    &method,
                    &url,
                    &sent,
                    with_body.then(|| body.clone().into()),
                );
                let resp = timeout_at(end, one)
                    .await
                    .map_err(|_| late(limit.as_secs_f32()))??;
                let status = resp.status().as_u16();
                let next = resp
                    .headers()
                    .get("location")
                    .filter(|_| !p.no_redirect && matches!(status, 301 | 302 | 303 | 307 | 308))
                    .and_then(|l| std::str::from_utf8(l.as_bytes()).ok())
                    .and_then(|l| url.join(l).ok())
                    .filter(|u| matches!(u.scheme(), "http" | "https"));
                let Some(next) = next else {
                    return Ok(read(resp, start, end, redirects, &url).await);
                };
                if redirects.len() >= MAX_REDIRECTS {
                    return Err(format!(
                        "The server redirected more than {MAX_REDIRECTS} times."
                    ));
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

        // ---- WebSocket ------------------------------------------------------

        async fn socket(
            &self,
            p: Prepared,
            teller: &Teller,
            orders: UnboundedReceiver<Command>,
        ) -> Outcome {
            let start = Instant::now();
            let limit = limit(&p);
            // the handshake is a request of HTTP/1.1: it goes through the
            // proxy and takes the cookies along as the others do
            let http = p.url.replacen("ws", "http", 1);
            let url = Url::parse(&http).map_err(|e| format!("{}: {e}", p.url))?;
            let key = handshake::client::generate_key();
            let mut headers = joined(p.headers.clone());
            headers.retain(|(n, _)| {
                ![
                    "connection",
                    "upgrade",
                    "sec-websocket-key",
                    "sec-websocket-version",
                    "sec-websocket-extensions",
                ]
                .iter()
                .any(|o| n.eq_ignore_ascii_case(o))
            });
            for (n, v) in [
                ("Connection", "Upgrade"),
                ("Upgrade", "websocket"),
                ("Sec-WebSocket-Version", "13"),
                ("Sec-WebSocket-Key", key.as_str()),
            ] {
                headers.push((n.into(), v.into()));
            }
            let one = self.one(Protocol::Http1, !p.no_cookies, "GET", &url, &headers, None);
            let resp = timeout(limit, one)
                .await
                .map_err(|_| late(limit.as_secs_f32()))??;
            if resp.status().as_u16() != 101 {
                let mut r = read(resp, start, start + limit, Vec::new(), &url).await;
                r.trouble = Some("The server did not open a WebSocket.".into());
                return Ok(r);
            }
            let mut out = head(&resp, &url);
            out.url = p.url.clone();
            let accepted = resp.headers().get("sec-websocket-accept").is_some_and(|v| {
                v.as_bytes() == handshake::derive_accept_key(key.as_bytes()).as_bytes()
            });
            if !accepted {
                return Err("The server's answer is not the one of a WebSocket.".into());
            }
            let io = resp.upgrade().await.map_err(|e| reason(&e, &url))?;
            let config = WebSocketConfig::default()
                .max_message_size(Some(MAX_BODY))
                .max_frame_size(Some(MAX_BODY));
            let mut ws = WebSocketStream::from_raw_socket(io, Role::Client, Some(config)).await;
            teller.tell(Event::Open);
            out.trouble = talk(&mut ws, p.steps, p.hang_up, start, limit, teller, orders)
                .await
                .err();
            out.millis = millis(start);
            Ok(out)
        }

        // ---- gRPC -------------------------------------------------------------

        async fn grpc(&self, p: Prepared, g: Grpc, teller: &Teller) -> Outcome {
            let limit = limit(&p);
            timeout(limit, self.call(p, g, teller))
                .await
                .map_err(|_| late(limit.as_secs_f32()))?
        }

        async fn call(&self, p: Prepared, g: Grpc, teller: &Teller) -> Outcome {
            use nex_http::grpc::Method;
            let url = Url::parse(&p.url).map_err(|e| format!("{}: {e}", p.url))?;
            let mut headers = joined(p.headers.clone());
            headers.retain(|(n, _)| {
                ![
                    "content-type",
                    "te",
                    "grpc-accept-encoding",
                    "grpc-encoding",
                ]
                .iter()
                .any(|o| n.eq_ignore_ascii_case(o))
            });
            for (n, v) in [("Content-Type", "application/grpc"), ("TE", "trailers")] {
                headers.push((n.into(), v.into()));
            }
            // a server that wants a token wants it for its description too
            let descriptors = match g.descriptors {
                Some(d) => d,
                None => {
                    self.describe(&url, &g.service, &headers, !p.no_cookies)
                        .await?
                }
            };
            let method = Method::find(&descriptors, &g.service, &g.method)?;
            let mut steps: VecDeque<Step> = VecDeque::new();
            for s in p.steps {
                steps.push_back(match s {
                    Step::Send(json) => Step::Send(method.encode(&json)?),
                    Step::Wait => Step::Wait,
                });
            }
            let messages = steps.iter().filter(|s| matches!(s, Step::Send(_))).count();
            if !method.takes_many() {
                if messages > 1 {
                    return Err(format!("{} takes one message only.", g.method));
                }
                if messages == 0 {
                    steps.push_front(Step::Send(method.encode(b"{}")?));
                }
                // such a server answers after the end of the message only
                steps.retain(|s| matches!(s, Step::Send(_)));
            }
            let start = Instant::now();
            // the messages go out while the answers come in
            let (feed, food) = tokio::sync::mpsc::unbounded_channel::<Bytes>();
            let mut feed = Some(feed);
            let mut waiting = 0;
            go_on(&mut steps, &mut feed, &mut waiting);
            let body = reqwest::Body::wrap(http_body_util::StreamBody::new(
                futures_util::stream::unfold(food, |mut food| async move {
                    let bytes = food.recv().await?;
                    let frame = Ok::<_, std::convert::Infallible>(http_body::Frame::data(bytes));
                    Some((frame, food))
                }),
            ));
            let resp = self
                .one(
                    Protocol::Http2,
                    !p.no_cookies,
                    "POST",
                    &url,
                    &headers,
                    Some(body),
                )
                .await?;
            let mut out = head(&resp, &url);
            let mut answers: Vec<Vec<u8>> = Vec::new();
            let mut size = 0;
            let mut buffer = Vec::new();
            let mut body = http::Response::<reqwest::Body>::from(resp).into_body();
            'body: while let Some(frame) = body.frame().await {
                let frame = match frame {
                    Ok(f) => f,
                    Err(e) => {
                        out.trouble = Some(said(&e));
                        break;
                    }
                };
                match frame.into_data() {
                    Ok(data) => {
                        // an error page, not messages
                        if out.status != 200 {
                            continue;
                        }
                        buffer.extend_from_slice(&data);
                        while let Some(m) = nex_http::grpc::unframe(&mut buffer)? {
                            let json = method.decode(&m)?;
                            teller.tell(Event::Message(Message {
                                sent: false,
                                binary: false,
                                data: json.clone(),
                                millis: millis(start),
                            }));
                            size += json.len();
                            if size > MAX_BODY {
                                out.truncated = true;
                                break 'body;
                            }
                            answers.push(json);
                            waiting -= 1;
                            go_on(&mut steps, &mut feed, &mut waiting);
                        }
                    }
                    Err(frame) => {
                        if let Ok(t) = frame.into_trailers() {
                            out.trailers = pairs(&t);
                        }
                    }
                }
            }
            drop(feed);
            // the status is in the headers when there is nothing else
            let find =
                |name: &str| nex_http::header(&out.trailers, name).or_else(|| out.header(name));
            let code = find("grpc-status").and_then(|s| s.trim().parse().ok());
            let message = find("grpc-message").map(nex_http::grpc::status_message);
            out.grpc = match code {
                Some(code) => Some(GrpcStatus {
                    code,
                    message: message.unwrap_or_default(),
                }),
                None if out.truncated => None,
                None => {
                    let what = if out.status == 200 {
                        "The server ended the call without a status."
                    } else {
                        "The answer is not one of a gRPC server."
                    };
                    out.trouble.get_or_insert(what.into());
                    None
                }
            };
            out.body = if method.answers_many() {
                let mut all = b"[".to_vec();
                all.extend(answers.join(&b","[..]));
                all.push(b']');
                all
            } else {
                answers.into_iter().next().unwrap_or_default()
            };
            out.millis = millis(start);
            Ok(out)
        }

        /// Asks the server to describe a service (server reflection).
        async fn describe(
            &self,
            url: &Url,
            service: &str,
            headers: &[(String, String)],
            cookies: bool,
        ) -> Result<Vec<u8>, String> {
            use nex_http::grpc::{unframe, Reflection, REFLECTION};
            const HINT: &str =
                "Name its .proto file with \"# @proto ./file.proto\" above the request.";
            let mut versions = REFLECTION.iter();
            let mut version = versions.next();
            let mut known = Reflection::new(service);
            while let Some(question) = known.question()? {
                loop {
                    let Some(v) = version else {
                        return Err(format!(
                            "The server does not describe its services (server reflection). {HINT}"
                        ));
                    };
                    let mut at = url.clone();
                    // a path before the service stays
                    let path = url.path().trim_end_matches('/');
                    let base = path.rsplitn(3, '/').nth(2).unwrap_or("");
                    at.set_path(&format!("{base}/{v}/ServerReflectionInfo"));
                    at.set_query(None);
                    let resp = self
                        .one(
                            Protocol::Http2,
                            cookies,
                            "POST",
                            &at,
                            headers,
                            Some(question.clone().into()),
                        )
                        .await?;
                    let whole = read(
                        resp,
                        Instant::now(),
                        Instant::now() + Duration::from_secs(30),
                        Vec::new(),
                        &at,
                    )
                    .await;
                    let code = nex_http::header(&whole.trailers, "grpc-status")
                        .or_else(|| whole.header("grpc-status"))
                        .and_then(|c| c.trim().parse::<u32>().ok());
                    let mut body = whole.body;
                    if whole.status == 200 && code.unwrap_or(0) == 0 {
                        if let Some(m) = unframe(&mut body)? {
                            known.answer(&m).map_err(|e| format!("{e} {HINT}"))?;
                            break;
                        }
                    }
                    match code {
                        // it wants a token, or the like
                        Some(c) if !matches!(c, 0 | 5 | 12) => {
                            let why = nex_http::header(&whole.trailers, "grpc-message")
                                .or_else(|| nex_http::header(&whole.headers, "grpc-message"))
                                .map(nex_http::grpc::status_message)
                                .unwrap_or_default();
                            return Err(format!(
                                "The server does not describe its services: {} {why}\n\n{HINT}",
                                nex_http::grpc_code(c)
                            ));
                        }
                        _ => version = versions.next(),
                    }
                }
            }
            Ok(known.finish())
        }
    }

    /// Sends the messages up to the next that waits for the server; after
    /// the last one the server is told so.
    fn go_on(
        steps: &mut VecDeque<Step>,
        feed: &mut Option<UnboundedSender<Bytes>>,
        waiting: &mut i64,
    ) {
        while *waiting <= 0 {
            match steps.pop_front() {
                Some(Step::Send(b)) => {
                    if let Some(f) = feed {
                        let _ = f.send(b.into());
                    }
                    *waiting = 0;
                }
                Some(Step::Wait) => *waiting += 1,
                None => {
                    *feed = None;
                    return;
                }
            }
        }
    }

    /// Sends the messages of a WebSocket request, then what is typed in
    /// the panel, until one side closes.
    async fn talk(
        ws: &mut WebSocketStream<reqwest::Upgraded>,
        steps: Vec<Step>,
        hang_up: bool,
        start: Instant,
        limit: Duration,
        teller: &Teller,
        mut orders: UnboundedReceiver<Command>,
    ) -> Result<(), String> {
        let mut steps = VecDeque::from(steps);
        // messages that came and were not waited for yet
        let mut unread = 0usize;
        let mut patience = Instant::now() + limit;
        // when the goodbye is over
        let mut closing: Option<Instant> = None;
        loop {
            while closing.is_none() {
                match steps.front() {
                    Some(Step::Send(_)) => {
                        if let Some(Step::Send(b)) = steps.pop_front() {
                            say(ws, b, start, teller).await?;
                            unread = 0;
                            patience = Instant::now() + limit;
                        }
                    }
                    Some(Step::Wait) if unread > 0 => {
                        unread -= 1;
                        steps.pop_front();
                        patience = Instant::now() + limit;
                    }
                    _ => break,
                }
            }
            if hang_up && steps.is_empty() && closing.is_none() {
                let _ = timeout(GOODBYE, ws.close(None)).await;
                closing = Some(Instant::now() + GOODBYE);
            }
            let waits = closing.is_none() && !steps.is_empty();
            let until = closing.unwrap_or(patience);
            tokio::select! {
                m = ws.next() => match m {
                    Some(Ok(tungstenite::Message::Text(t))) => {
                        unread += 1;
                        teller.tell(Event::Message(Message {
                            data: t.as_bytes().to_vec(),
                            millis: millis(start),
                            ..Default::default()
                        }));
                    }
                    Some(Ok(tungstenite::Message::Binary(b))) => {
                        unread += 1;
                        teller.tell(Event::Message(Message {
                            binary: true,
                            data: b.to_vec(),
                            millis: millis(start),
                            ..Default::default()
                        }));
                    }
                    Some(Ok(tungstenite::Message::Close(f))) => {
                        // the answer to it goes out with the next read
                        if closing.is_none() {
                            closing = Some(Instant::now() + GOODBYE);
                            let why = f.and_then(|f| goodbye(&f));
                            if let Some(why) = why.or_else(|| unanswered(&steps)) {
                                // until the connection ends, but not longer
                                let _ = timeout(GOODBYE, async {
                                    while let Some(Ok(_)) = ws.next().await {}
                                })
                                .await;
                                return Err(why);
                            }
                        }
                    }
                    Some(Ok(_)) => {}
                    None
                    | Some(Err(
                        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed,
                    )) => {
                        return match unanswered(&steps) {
                            Some(why) if closing.is_none() => Err(why),
                            _ => Ok(()),
                        }
                    }
                    Some(Err(e)) if closing.is_none() => {
                        return Err(format!("The connection broke: {e}"));
                    }
                    Some(Err(_)) => return Ok(()),
                },
                o = orders.recv(), if closing.is_none() => match o {
                    Some(Command::Send(b)) => say(ws, b, start, teller).await?,
                    Some(Command::Close) | None => {
                        steps.clear();
                        let _ = timeout(GOODBYE, ws.close(None)).await;
                        closing = Some(Instant::now() + GOODBYE);
                    }
                },
                () = tokio::time::sleep_until(until), if waits || closing.is_some() => {
                    if closing.is_some() {
                        return Ok(());
                    }
                    let _ = timeout(GOODBYE, ws.close(None)).await;
                    return Err(format!(
                        "The server did not answer a message within {} s (# @timeout sets how long to wait).",
                        limit.as_secs_f32()
                    ));
                }
            }
        }
    }

    /// The connection ends while the request still has something to do.
    fn unanswered(steps: &VecDeque<Step>) -> Option<String> {
        let why = "The server closed the connection before all messages were sent and answered.";
        (!steps.is_empty()).then(|| why.to_string())
    }

    /// Why a server closed the connection, unless all is well.
    fn goodbye(f: &CloseFrame) -> Option<String> {
        let code = u16::from(f.code);
        if matches!(code, 1000 | 1001 | 1005) {
            return None;
        }
        Some(
            format!("The server closed the connection: {code} {}", f.reason)
                .trim_end()
                .to_string(),
        )
    }

    async fn say(
        ws: &mut WebSocketStream<reqwest::Upgraded>,
        bytes: Vec<u8>,
        start: Instant,
        teller: &Teller,
    ) -> Result<(), String> {
        let (message, binary) = match String::from_utf8(bytes.clone()) {
            Ok(t) => (tungstenite::Message::text(t), false),
            Err(_) => (tungstenite::Message::binary(bytes.clone()), true),
        };
        ws.send(message)
            .await
            .map_err(|e| format!("The message was not sent: {e}"))?;
        teller.tell(Event::Message(Message {
            sent: true,
            binary,
            data: bytes,
            millis: millis(start),
        }));
        Ok(())
    }

    fn millis(start: Instant) -> u64 {
        start.elapsed().as_millis() as u64
    }

    fn limit(p: &Prepared) -> Duration {
        Duration::from_secs_f32(p.timeout.unwrap_or(TIMEOUT).clamp(0.001, 86_400.0))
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

    /// The innermost reason: the outer ones say "error sending request".
    fn said(e: &(dyn std::error::Error + 'static)) -> String {
        let mut e = e;
        while let Some(inner) = e.source() {
            e = inner;
        }
        e.to_string()
    }

    fn reason(e: &reqwest::Error, url: &Url) -> String {
        let host = url.host_str().unwrap_or("the server");
        let mut chain = Vec::new();
        let mut inner = e.source();
        while let Some(i) = inner {
            chain.push(i.to_string());
            inner = i.source();
        }
        let last = chain.last().cloned().unwrap_or_else(|| e.to_string());
        if chain.iter().any(|c| c.contains("dns error")) {
            format!("The host {host} was not found.")
        } else if e.is_connect() {
            format!("Cannot connect to {host}: {last}")
        } else {
            last
        }
    }

    fn pairs(headers: &http::HeaderMap) -> Vec<(String, String)> {
        headers
            .iter()
            .map(|(n, v)| {
                (
                    n.to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect()
    }

    /// A response without its body.
    fn head(resp: &reqwest::Response, url: &Url) -> Response {
        let said = resp.extensions().get::<hyper::ext::ReasonPhrase>();
        let version = resp.version();
        Response {
            status: resp.status().as_u16(),
            reason: match said {
                Some(r) => String::from_utf8_lossy(r.as_bytes()).into_owned(),
                None => resp.status().canonical_reason().unwrap_or("").to_string(),
            },
            version: if version == http::Version::HTTP_2 {
                "HTTP/2".into()
            } else {
                format!("{version:?}")
            },
            url: url.to_string(),
            headers: pairs(resp.headers()),
            ..Default::default()
        }
    }

    async fn read(
        resp: reqwest::Response,
        start: Instant,
        end: Instant,
        redirects: Vec<(u16, String)>,
        url: &Url,
    ) -> Response {
        let mut out = head(&resp, url);
        out.redirects = redirects;
        let mut body = http::Response::<reqwest::Body>::from(resp).into_body();
        loop {
            match timeout_at(end, body.frame()).await {
                Ok(None) => break,
                Ok(Some(Ok(frame))) => match frame.into_data() {
                    Ok(data) => {
                        out.body.extend_from_slice(&data);
                        if out.body.len() >= MAX_BODY {
                            out.body.truncate(MAX_BODY);
                            out.truncated = true;
                            break;
                        }
                    }
                    Err(frame) => {
                        if let Ok(t) = frame.into_trailers() {
                            out.trailers = pairs(&t);
                        }
                    }
                },
                // what arrived is shown (a stream that never ends)
                Ok(Some(Err(_))) | Err(_) => {
                    out.truncated = true;
                    break;
                }
            }
        }
        out.millis = millis(start);
        out
    }

    impl Call {
        pub(super) fn next(&mut self) -> Option<Event> {
            use mpsc::TryRecvError;
            match self.rx.try_recv() {
                Ok(e) => Some(e),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Event::End(Box::new(Err("The request failed.".into()))))
                }
            }
        }

        /// Sends a message into an open WebSocket.
        pub fn say(&self, text: String) {
            let _ = self.commands.send(Command::Send(text.into_bytes()));
        }

        /// Says goodbye to a WebSocket: the outcome comes when it is closed.
        pub fn close(&mut self) {
            let _ = self.commands.send(Command::Close);
        }

        pub fn cancel(&self) {
            self.task.abort();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::{BufRead, BufReader, Read, Write};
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
            finish(c.send(p, || {}))
        }

        fn finish(mut call: Call) -> Outcome {
            loop {
                if let Some(o) = call.poll() {
                    return o;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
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
            let t = send(&c, p).unwrap().text();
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
    use nex_http::prepare::{Kind, Step};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// What the browser's WebSocket says.
    enum Heard {
        /// The protocol the server chose.
        Open(String),
        Message(bool, Vec<u8>),
        Closed(u16, String),
    }

    /// A WebSocket of the browser.
    pub struct Socket {
        heard: Rc<RefCell<VecDeque<Heard>>>,
        steps: VecDeque<Step>,
        hang_up: bool,
        /// Messages that came and were not waited for yet.
        unread: usize,
        open: bool,
        closing: bool,
        /// How long an answer may take, and until when this one may.
        limit: f32,
        until: f64,
        start: f64,
        out: Response,
    }

    /// The browser keeps the connections and the cookies.
    #[derive(Clone, Default)]
    pub struct Client;

    fn call(got: Rc<RefCell<VecDeque<Event>>>, call: wasm_bindgen::JsValue) -> Call {
        Call {
            open: false,
            messages: VecDeque::new(),
            bytes: 0,
            dropped: false,
            got,
            call,
            socket: None,
        }
    }

    impl Client {
        pub fn send(&self, p: Prepared, wake: impl Fn() + 'static) -> Call {
            match p.kind {
                Kind::Http => self.http(p, wake),
                Kind::WebSocket => self.socket(p, wake),
                Kind::Grpc(_) => {
                    let e = "A browser cannot send gRPC requests. NotepadEX for the desktop can.";
                    let end = Event::End(Box::new(Err(e.into())));
                    call(
                        Rc::new(RefCell::new([end].into())),
                        wasm_bindgen::JsValue::NULL,
                    )
                }
            }
        }

        fn http(&self, p: Prepared, wake: impl Fn() + 'static) -> Call {
            let got: Rc<RefCell<VecDeque<Event>>> = Default::default();
            let to = got.clone();
            let start = js_sys::Date::now();
            let headers = serde_json::to_string(&p.headers).unwrap_or_default();
            let timeout = p.timeout.unwrap_or(TIMEOUT);
            let body = (!p.body.is_empty()).then_some(p.body);
            let sent = crate::platform::http_send(
                &p.method,
                &p.url,
                &headers,
                body,
                !p.no_redirect,
                f64::from(timeout) * 1000.0,
                move |status, reason, headers, url, body| {
                    let outcome = if status == 0 {
                        Err(match reason.as_str() {
                            "timeout" => late(timeout),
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
                            millis: since(start),
                            ..Default::default()
                        })
                    };
                    to.borrow_mut().push_back(Event::End(Box::new(outcome)));
                    wake();
                },
            );
            call(got, sent)
        }

        fn socket(&self, p: Prepared, wake: impl Fn() + 'static) -> Call {
            let heard: Rc<RefCell<VecDeque<Heard>>> = Default::default();
            let to = heard.clone();
            let protocols = nex_http::header(&p.headers, "sec-websocket-protocol").unwrap_or("");
            let sent =
                crate::platform::socket_open(&p.url, protocols, move |kind, code, text, bytes| {
                    to.borrow_mut().push_back(match kind {
                        0 => Heard::Open(text),
                        1 => Heard::Message(false, text.into_bytes()),
                        2 => Heard::Message(true, bytes),
                        _ => Heard::Closed(code, text),
                    });
                    wake();
                });
            let limit = p.timeout.unwrap_or(TIMEOUT);
            let start = js_sys::Date::now();
            let mut call = call(Default::default(), sent);
            call.socket = Some(Socket {
                heard,
                steps: p.steps.into(),
                hang_up: p.hang_up,
                unread: 0,
                open: false,
                closing: false,
                limit,
                until: start + f64::from(limit) * 1000.0,
                start,
                out: Response {
                    status: 101,
                    url: p.url,
                    ..Default::default()
                },
            });
            call
        }
    }

    fn since(start: f64) -> u64 {
        (js_sys::Date::now() - start).max(0.0) as u64
    }

    impl Socket {
        fn message(&self, sent: bool, binary: bool, data: Vec<u8>) -> Event {
            Event::Message(Message {
                sent,
                binary,
                data,
                millis: since(self.start),
            })
        }

        fn end(&mut self, trouble: Option<String>) -> Event {
            let mut out = std::mem::take(&mut self.out);
            out.millis = since(self.start);
            out.trouble = trouble;
            Event::End(Box::new(Ok(out)))
        }

        fn patience(&mut self) {
            self.until = js_sys::Date::now() + f64::from(self.limit) * 1000.0;
        }

        fn next(&mut self, js: &wasm_bindgen::JsValue) -> Option<Event> {
            let heard = self.heard.borrow_mut().pop_front();
            match heard {
                Some(Heard::Open(protocol)) => {
                    self.open = true;
                    self.patience();
                    if !protocol.is_empty() {
                        self.out
                            .headers
                            .push(("sec-websocket-protocol".into(), protocol));
                    }
                    return Some(Event::Open);
                }
                Some(Heard::Message(binary, data)) => {
                    self.unread += 1;
                    return Some(self.message(false, binary, data));
                }
                Some(Heard::Closed(..)) if !self.open => {
                    return Some(Event::End(Box::new(Err(
                        "The WebSocket could not be opened. The browser does not say why.".into(),
                    ))));
                }
                Some(Heard::Closed(code, why)) => {
                    let trouble = if self.closing {
                        None
                    } else if !matches!(code, 1000 | 1001 | 1005) {
                        let said = format!("The server closed the connection: {code} {why}");
                        Some(said.trim_end().to_string())
                    } else if !self.steps.is_empty() {
                        Some("The server closed the connection before all messages were sent and answered.".into())
                    } else {
                        None
                    };
                    return Some(self.end(trouble));
                }
                None => {}
            }
            if self.closing {
                return None;
            }
            if self.open {
                if matches!(self.steps.front(), Some(Step::Wait)) && self.unread > 0 {
                    self.unread -= 1;
                    self.steps.pop_front();
                    self.patience();
                    return self.next(js);
                }
                if matches!(self.steps.front(), Some(Step::Send(_))) {
                    if let Some(Step::Send(b)) = self.steps.pop_front() {
                        self.unread = 0;
                        self.patience();
                        return Some(self.say(js, b));
                    }
                }
                if self.steps.is_empty() {
                    if self.hang_up {
                        self.closing = true;
                        crate::platform::socket_close(js);
                    }
                    return None;
                }
            }
            if js_sys::Date::now() > self.until {
                self.closing = true;
                crate::platform::socket_close(js);
                if !self.open {
                    return Some(Event::End(Box::new(Err(late(self.limit)))));
                }
                let why = format!(
                    "The server did not answer a message within {} s (# @timeout sets how long to wait).",
                    self.limit
                );
                return Some(self.end(Some(why)));
            }
            None
        }

        fn say(&self, js: &wasm_bindgen::JsValue, data: Vec<u8>) -> Event {
            let binary = match std::str::from_utf8(&data) {
                Ok(t) => {
                    crate::platform::socket_say(js, t);
                    false
                }
                Err(_) => {
                    crate::platform::socket_say_bytes(js, &data);
                    true
                }
            };
            self.message(true, binary, data)
        }
    }

    impl Call {
        pub(super) fn next(&mut self) -> Option<Event> {
            if let Some(e) = self.got.borrow_mut().pop_front() {
                return Some(e);
            }
            self.socket.as_mut()?.next(&self.call)
        }

        /// Sends a message into an open WebSocket.
        pub fn say(&self, text: String) {
            if let Some(s) = &self.socket {
                let e = s.say(&self.call, text.into_bytes());
                self.got.borrow_mut().push_back(e);
            }
        }

        /// Says goodbye to a WebSocket: the outcome comes when it is closed.
        pub fn close(&mut self) {
            if let Some(s) = &mut self.socket {
                s.closing = true;
                crate::platform::socket_close(&self.call);
            }
        }

        pub fn cancel(&self) {
            if self.socket.is_some() {
                crate::platform::socket_close(&self.call);
            } else if !self.call.is_null() {
                crate::platform::http_cancel(&self.call);
            }
        }
    }
}
