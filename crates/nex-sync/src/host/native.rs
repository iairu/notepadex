//! Desktop host: a worker thread, blocking HTTP, a file for the link.

use super::{handle, parse_redirect, Command, Event, DESKTOP_REDIRECT_PORT, DESKTOP_REDIRECT_URI};
use crate::{Client, HttpRequest, HttpResponse, Platform, SyncEngine};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Native {
    agent: ureq::Agent,
}

impl Platform for Native {
    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        // Development hook: talk to `examples/fake_dropbox` instead.
        #[cfg(debug_assertions)]
        let request = match std::env::var("NOTEPADEX_DROPBOX_TEST_SERVER") {
            Ok(server) => HttpRequest {
                url: request
                    .url
                    .replace("https://api.dropboxapi.com", &server)
                    .replace("https://content.dropboxapi.com", &server),
                ..request
            },
            Err(_) => request,
        };
        let mut call = self.agent.request(request.method, &request.url);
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

    fn random_bytes(&self, buf: &mut [u8]) {
        random_bytes(buf);
    }

    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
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

pub struct Host {
    commands: Sender<Command>,
    events: Receiver<Event>,
}

impl Host {
    /// `wake` is called, from the worker thread, when events are waiting.
    pub fn new(app_key: &str, wake: impl Fn() + Send + 'static) -> Host {
        Self::with_client(Client::dropbox(app_key), wake)
    }

    /// A host for any service; `wake` as in [`new`](Self::new).
    pub fn with_client(client: Client, wake: impl Fn() + Send + 'static) -> Host {
        let (commands, inbox) = channel::<Command>();
        let (outbox, events) = channel();
        let mut engine = SyncEngine::with_client(client, Self::load("sync").as_deref());
        std::thread::Builder::new()
            .name("cloud-sync".into())
            .spawn(move || {
                let platform = Native {
                    agent: ureq::AgentBuilder::new()
                        .timeout_connect(Duration::from_secs(15))
                        .timeout(Duration::from_secs(120))
                        .user_agent("NotepadEX")
                        .try_proxy_from_env(true)
                        .build(),
                };
                while let Ok(first) = inbox.recv() {
                    // Everything that queued up meanwhile is one batch.
                    let mut batch = vec![first];
                    batch.extend(inbox.try_iter());
                    let (events, state) = pollster::block_on(handle(&mut engine, &platform, batch));
                    if let Some(state) = state {
                        Self::save("sync", &state);
                    }
                    for event in events {
                        if outbox.send(event).is_err() {
                            return;
                        }
                    }
                    wake();
                }
            })
            .expect("a thread can be started");
        Host { commands, events }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Waits for events, for the last sync before the application quits.
    pub fn wait(&self, timeout: Duration) -> Vec<Event> {
        self.events.recv_timeout(timeout).into_iter().collect()
    }

    /// Starts linking. The service sends the browser back to a listener on
    /// this machine; when the port is taken, Dropbox shows the code
    /// instead and the user pastes it ([`Command::FinishLink`]). (The other
    /// services cannot: the link fails with [`Event::LinkFailed`].)
    ///
    /// Returns whether the browser comes back by itself (true) or the user
    /// has to paste the code (false).
    pub fn begin_link(&self) -> bool {
        let redirect_uri = match TcpListener::bind(("127.0.0.1", DESKTOP_REDIRECT_PORT)) {
            Ok(listener) => {
                let commands = self.commands.clone();
                let _ = std::thread::Builder::new()
                    .name("cloud-link".into())
                    .spawn(move || listen(listener, commands));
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
        let path = dir.join(format!("{name}.json"));
        let tmp = dir.join(format!("{name}.json.tmp"));
        let written = write_private(&tmp, value).and_then(|()| std::fs::rename(&tmp, &path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// The file holds the link to the account: readable by the user only.
fn write_private(path: &std::path::Path, value: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(value.as_bytes())
}

/// Serves the redirect of one authorization, for five minutes at most.
fn listen(listener: TcpListener, commands: Sender<Command>) {
    let _ = listener.set_nonblocking(true);
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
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

    /// Talks to the real Dropbox: `cargo test -p nex-sync --features host -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn dropbox_refuses_a_made_up_token() {
        let platform = Native {
            agent: ureq::AgentBuilder::new().try_proxy_from_env(true).build(),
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
