//! The kernels of a running Jupyter server (JupyterLab, Notebook,
//! JupyterHub): made and ended with its REST API, and spoken to over a
//! WebSocket, on which every message is JSON that names its channel.

use crate::jupyter::{forward, serve, Chan, In, Link, Message, Process, Signer, Wire};
use crate::kernel::{Cmd, Emit, Event};
use crate::kernelspec::{KernelSpec, Launch, Place, WebServer};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message as Frame};
use tokio_tungstenite::Connector;

/// Proxies in front of a server close quiet connections.
const PING: Duration = Duration::from_secs(30);

impl WebServer {
    /// The address as Jupyter prints it or the browser shows it
    /// (`http://localhost:8888/lab?token=abc`), or without a token in it.
    pub fn parse(address: &str) -> Option<WebServer> {
        let text = address.trim();
        let text = if text.contains("://") {
            text.to_string()
        } else {
            format!("http://{text}")
        };
        let mut u = url::Url::parse(&text).ok()?;
        if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
            return None;
        }
        let token = u
            .query_pairs()
            .find(|(k, _)| k == "token")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        u.set_query(None);
        u.set_fragment(None);
        let _ = u.set_username("");
        let _ = u.set_password(None);
        // the page that was open is no part of the server's address
        let parts: Vec<String> = u.path().split('/').map(String::from).collect();
        let page = ["lab", "tree", "notebooks", "login", "doc", "edit"];
        let end = parts.iter().position(|p| page.contains(&p.as_str()));
        u.set_path(&parts[..end.unwrap_or(parts.len())].join("/"));
        Some(WebServer {
            url: u.as_str().trim_end_matches('/').to_string(),
            token,
        })
    }

    /// The host, for people.
    pub fn label(&self) -> String {
        let url = self.url.as_str();
        url.split_once("://").map_or(url, |(_, r)| r).to_string()
    }

    fn ask(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
        let agent = AGENT.get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(15))
                .timeout(Duration::from_secs(60))
                // a login page is no answer, and the token is for this server
                .redirects(0)
                // straight to the server, as the WebSocket goes: a proxy
                // cannot reach this computer, and would see the token
                .try_proxy_from_env(false)
                .build()
        });
        let mut req = agent
            .request(method, &format!("{}{path}", self.url))
            .set("Accept", "application/json");
        if !self.token.is_empty() {
            req = req.set("Authorization", &format!("token {}", self.token));
        }
        let answer = match body {
            Some(b) => req
                .set("Content-Type", "application/json")
                .send_string(&b.to_string()),
            None => req.call(),
        };
        let denied = "the token is missing or wrong";
        match answer {
            Ok(r) if (300..400).contains(&r.status()) => Err(denied.into()),
            Ok(r) if r.status() == 204 => Ok(Value::Null),
            Ok(r) => {
                let text = r.into_string().map_err(|e| e.to_string())?;
                serde_json::from_str(&text).map_err(|_| "this is no Jupyter server".to_string())
            }
            Err(ureq::Error::Status(401 | 403, _)) => Err(denied.into()),
            Err(ureq::Error::Status(404, _)) => Err("this is no Jupyter server".into()),
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                let v: Value = serde_json::from_str(&text).unwrap_or_default();
                let why = v["message"].as_str().unwrap_or("");
                Err(format!("the server answered {code} {why}")
                    .trim_end()
                    .to_string())
            }
            Err(e) => Err(e.to_string()),
        }
        .map_err(|e| format!("{}: {e}", self.label()))
    }

    /// How many kernels it runs, whoever started them.
    pub fn running(&self) -> Result<usize, String> {
        let list = self.ask("GET", "/api/kernels", None)?;
        Ok(list.as_array().map_or(0, Vec::len))
    }

    /// The kernels the server can start.
    pub fn kernels(&self) -> Result<Vec<KernelSpec>, String> {
        let v = self.ask("GET", "/api/kernelspecs", None)?;
        let list = v["kernelspecs"]
            .as_object()
            .ok_or_else(|| format!("{}: this is no Jupyter server", self.label()))?;
        let mut out: Vec<KernelSpec> = list
            .iter()
            .map(|(name, k)| KernelSpec {
                name: name.clone(),
                display_name: k["spec"]["display_name"]
                    .as_str()
                    .unwrap_or(name)
                    .to_string(),
                language: k["spec"]["language"].as_str().unwrap_or("").to_lowercase(),
                // the server knows how
                launch: Launch::Jupyter {
                    argv: Vec::new(),
                    env: Default::default(),
                    interrupt_message: false,
                },
                dir: None,
                place: Place::Web(self.clone()),
            })
            .collect();
        out.sort_by_key(|k| k.display_name.to_lowercase());
        Ok(out)
    }
}

/// A kernel of the server.
struct Remote {
    server: WebServer,
    id: String,
    /// Why the connection ended, once it has.
    broken: Arc<Mutex<Option<String>>>,
}

impl Process for Remote {
    fn stopped(&mut self) -> bool {
        false
    }

    fn interrupt(&mut self) -> bool {
        // (not on this thread: outputs go on meanwhile)
        let (server, path) = (
            self.server.clone(),
            format!("/api/kernels/{}/interrupt", self.id),
        );
        std::thread::spawn(move || server.ask("POST", &path, Some(json!({}))));
        true
    }

    fn why(&mut self, what: &str) -> String {
        let broken = self.broken.lock().unwrap_or_else(|e| e.into_inner());
        match broken.as_ref() {
            Some(e) => format!("The connection to {} ended: {e}", self.server.label()),
            None => format!("The kernel on {} {what}.", self.server.label()),
        }
    }

    fn end(&mut self, _asked: bool) {
        let path = format!("/api/kernels/{}", self.id);
        for _ in 0..5 {
            match self.server.ask("DELETE", &path, None) {
                // it cannot while it starts a kernel that crashed again
                Err(e) if e.contains("the server answered 5") => {
                    std::thread::sleep(Duration::from_secs(1))
                }
                _ => return,
            }
        }
    }
}

/// The WebSocket's writing end.
struct Web {
    signer: Signer,
    tx: UnboundedSender<Frame>,
}

impl Wire for Web {
    fn send(
        &mut self,
        chan: Chan,
        msg_type: &str,
        content: Value,
        buffers: &[Vec<u8>],
    ) -> Option<String> {
        let (id, header) = self.signer.header(msg_type);
        let channel = match chan {
            // the server ends kernels itself
            Chan::Control if msg_type == "shutdown_request" => return Some(id),
            Chan::Control => "control",
            Chan::Shell => "shell",
            Chan::Stdin => "stdin",
        };
        let text = json!({
            "header": header,
            "parent_header": {},
            "metadata": {},
            "content": content,
            "channel": channel,
            "buffers": [],
        })
        .to_string();
        let frame = if buffers.is_empty() {
            Frame::text(text)
        } else {
            Frame::binary(pack(text.as_bytes(), buffers))
        };
        self.tx.send(frame).ok().map(|_| id)
    }
}

/// A message with bytes: how many parts there are, where each starts, and
/// the parts, the JSON first.
fn pack(json: &[u8], buffers: &[Vec<u8>]) -> Vec<u8> {
    let parts: Vec<&[u8]> = std::iter::once(json)
        .chain(buffers.iter().map(Vec::as_slice))
        .collect();
    let mut out = (parts.len() as u32).to_be_bytes().to_vec();
    let mut at = 4 * (parts.len() + 1);
    for p in &parts {
        out.extend((at as u32).to_be_bytes());
        at += p.len();
    }
    parts.iter().for_each(|p| out.extend_from_slice(p));
    out
}

fn unpack(b: &[u8]) -> Option<(&[u8], Vec<Vec<u8>>)> {
    let number = |i: usize| -> Option<usize> {
        let n = b.get(4 * i..4 * i + 4)?;
        Some(u32::from_be_bytes(n.try_into().ok()?) as usize)
    };
    let count = number(0)?;
    if count == 0 || count > b.len() / 4 {
        return None;
    }
    let part = |i: usize| {
        let end = if i < count { number(i + 1)? } else { b.len() };
        b.get(number(i)?..end)
    };
    let buffers = (2..=count)
        .map(|i| part(i).map(<[u8]>::to_vec))
        .collect::<Option<_>>()?;
    Some((part(1)?, buffers))
}

fn incoming(json: &[u8], buffers: Vec<Vec<u8>>) -> Option<In> {
    let mut v: Value = serde_json::from_slice(json).ok()?;
    let m = Message {
        msg_type: v["header"]["msg_type"].as_str()?.to_string(),
        parent: v["parent_header"]["msg_id"].as_str().map(String::from),
        content: v["content"].take(),
        buffers,
    };
    match v["channel"].as_str()? {
        "shell" => Some(In::Shell(m)),
        "iopub" => Some(In::IoPub(m)),
        "stdin" => Some(In::Stdin(m)),
        _ => None,
    }
}

/// Whom the server's certificate may come from: whom the system trusts.
fn trust() -> Result<Arc<rustls::ClientConfig>, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Carries frames both ways until one side ends: why.
async fn carry(
    address: String,
    token: String,
    mut out: UnboundedReceiver<Frame>,
    tx: &Sender<In>,
) -> Result<(), String> {
    let text = |e: tungstenite::Error| e.to_string();
    let mut request = address.as_str().into_client_request().map_err(text)?;
    if !token.is_empty() {
        let value = format!("token {token}")
            .parse()
            .map_err(|_| "the token has characters it cannot have".to_string())?;
        request.headers_mut().insert("Authorization", value);
    }
    let connector = if address.starts_with("wss:") {
        Connector::Rustls(trust()?)
    } else {
        Connector::Plain
    };
    // a plot can be large
    let limits = WebSocketConfig::default()
        .max_message_size(Some(1 << 30))
        .max_frame_size(Some(1 << 30));
    let connect = tokio_tungstenite::connect_async_tls_with_config(
        request,
        Some(limits),
        true,
        Some(connector),
    );
    let (socket, _) = tokio::time::timeout(Duration::from_secs(30), connect)
        .await
        .map_err(|_| "it did not answer".to_string())?
        .map_err(text)?;
    let (mut write, mut read) = socket.split();
    let mut ping = tokio::time::interval(PING);
    loop {
        tokio::select! {
            f = out.recv() => match f {
                Some(f) => write.send(f).await.map_err(text)?,
                None => {
                    let _ = write.close().await;
                    return Ok(());
                }
            },
            _ = ping.tick() => {
                write.send(Frame::Ping(Default::default())).await.map_err(text)?
            }
            f = read.next() => {
                let m = match f {
                    None | Some(Ok(Frame::Close(_))) => {
                        return Err("the server closed it".into());
                    }
                    Some(Err(e)) => return Err(text(e)),
                    Some(Ok(Frame::Text(t))) => incoming(t.as_bytes(), Vec::new()),
                    Some(Ok(Frame::Binary(b))) => {
                        unpack(&b).and_then(|(json, buffers)| incoming(json, buffers))
                    }
                    Some(Ok(_)) => None,
                };
                if let Some(m) = m {
                    if tx.send(m).is_err() {
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// Starts kernel `name` of `server` and runs it.
pub(crate) fn run(server: &WebServer, name: &str, cmds: Receiver<Cmd>, emit: Emit) {
    let died = |message: String| emit.send(Event::Died { message });
    let made = match server.ask("POST", "/api/kernels", Some(json!({"name": name}))) {
        Ok(v) => v,
        Err(e) => return died(e),
    };
    let Some(id) = made["id"].as_str().map(String::from) else {
        return died(format!("{}: it started no kernel", server.label()));
    };
    let signer = Signer::new("");
    let session = String::from_utf8_lossy(signer.identity()).into_owned();
    // http: to ws:, https: to wss:
    let address = format!(
        "ws{}/api/kernels/{id}/channels?session_id={session}",
        server.url.trim_start_matches("http")
    );
    let (tx, inbox) = channel::<In>();
    let (frames, out) = unbounded_channel();
    let broken = Arc::new(Mutex::new(None));
    {
        let (tx, broken, token) = (tx.clone(), broken.clone(), server.token.clone());
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let end = match runtime {
                Ok(r) => r.block_on(carry(address, token, out, &tx)),
                Err(e) => Err(e.to_string()),
            };
            if let Err(e) = end {
                *broken.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            }
            let _ = tx.send(In::Closed);
        });
    }
    forward(cmds, tx);
    serve(
        Link {
            wire: Box::new(Web { signer, tx: frames }),
            process: Box::new(Remote {
                server: server.clone(),
                id,
                broken,
            }),
            inbox,
        },
        emit,
    );
}
