//! `notepadex --mcp-stdio`: the MCP server for clients that start their
//! servers as programs and talk over standard input and output (Claude
//! Desktop). Each line read is a JSON-RPC message, passed on to the
//! server of the running NotepadEX (`http://127.0.0.1:<port>/mcp`); its
//! answer is written back as one line.
//!
//! When NotepadEX is not running and its MCP server is enabled, the
//! bridge starts it. When the server is off, every request is answered
//! with an error that says how to turn it on.
//!
//! The client gives the server's key in [`VARIABLE`], from the copied setup.
//! The bridge never looks the key up by itself: every program can start it.

use super::key::VARIABLE;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// The settings stored in `config.xml` (the defaults where none are).
fn stored_settings() -> super::Settings {
    crate::good_copies::only_read();
    let mut dialogs = crate::dialogs::Dialogs::new();
    crate::config::apply_dialogs(&mut dialogs, &crate::config::read());
    super::settings(dialogs.preference_page(super::PAGE))
}

/// Runs the bridge until standard input ends; the process's exit code.
pub fn run() -> i32 {
    let settings = stored_settings();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let key = std::env::var(VARIABLE).unwrap_or_default();
    let mut launched = false;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut answer = post(settings.port, &key, line);
        if answer.as_ref().is_err_and(|e| !is_refusal(e)) && settings.enabled && !launched {
            launched = true;
            if launch() {
                answer = wait_and_post(settings.port, &key, line);
            }
        }
        let out = match answer {
            Ok(Some(body)) => body,
            Ok(None) => continue,
            Err(e) => match serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|m| m.get("id").filter(|_| m.get("method").is_some()).cloned())
            {
                Some(id) => {
                    let why = if is_refusal(&e) {
                        e.to_string()
                    } else if settings.enabled {
                        format!("NotepadEX is not running or its MCP server cannot be reached at {} ({e}). Start NotepadEX and try again.", super::url(settings.port))
                    } else {
                        "The MCP server of NotepadEX is off. Turn it on in NotepadEX: Settings > Preferences > MCP Server > Enable the MCP server.".to_string()
                    };
                    super::protocol::error(id, -32000, &why).to_string()
                }
                None => continue,
            },
        };
        if writeln!(stdout, "{out}")
            .and_then(|_| stdout.flush())
            .is_err()
        {
            break;
        }
    }
    0
}

/// Starts NotepadEX, without the bridge's standard input and output.
fn launch() -> bool {
    let Ok(exe) = crate::appimage::program() else {
        return false;
    };
    std::process::Command::new(exe)
        .env_remove(VARIABLE)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

/// Posts once NotepadEX listens, for up to 20 seconds.
fn wait_and_post(port: u16, key: &str, body: &str) -> std::io::Result<Option<String>> {
    let start = Instant::now();
    loop {
        match post(port, key, body) {
            Err(e) if !is_refusal(&e) && start.elapsed() < Duration::from_secs(20) => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(250));
            }
            r => return r,
        }
    }
}

/// NotepadEX runs, and does not let this client in.
fn is_refusal(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
}

/// Posts one message; the answer's body, none for 202 Accepted.
fn post(port: u16, key: &str, body: &str) -> std::io::Result<Option<String>> {
    let mut s = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    )?;
    s.set_read_timeout(Some(Duration::from_secs(60)))?;
    // no line break in it may add a header
    let key: String = key.chars().filter(char::is_ascii_graphic).collect();
    write!(
        s,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    s.flush()?;
    let mut reader = BufReader::new(s);
    let mut status = String::new();
    reader.read_line(&mut status)?;
    let code: u16 = status
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| std::io::Error::other("not an HTTP answer"))?;
    let mut len = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((n, v)) = l.split_once(':') {
            if n.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse::<usize>().ok();
            }
        }
    }
    let mut out = Vec::new();
    match len {
        Some(n) => {
            out.resize(n, 0);
            reader.read_exact(&mut out)?;
        }
        None => {
            reader.read_to_end(&mut out)?;
        }
    }
    match code {
        202 => Ok(None),
        200 => Ok(Some(String::from_utf8_lossy(&out).trim().to_string())),
        401 | 503 => Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            String::from_utf8_lossy(&out).into_owned(),
        )),
        _ => Err(std::io::Error::other(format!(
            "HTTP {code}: {}",
            String::from_utf8_lossy(&out)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posts_to_the_server() {
        let (tx, rx) = std::sync::mpsc::channel::<super::super::protocol::Call>();
        std::thread::spawn(move || {
            for call in rx {
                let _ = call.reply.send(Ok("hi".into()));
            }
        });
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let _server =
            super::super::http::Server::start(port, tx, std::sync::Arc::new(|| {})).unwrap();
        let answer = post(
            port,
            "test-key",
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        )
        .unwrap()
        .unwrap();
        // compared as JSON: the key order depends on serde_json's
        // preserve_order feature, which other crates can turn on
        let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(
            answer,
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {}})
        );
        let none = post(
            port,
            "test-key",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        )
        .unwrap();
        assert!(none.is_none());
        let refused = post(port, "", r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
        assert!(is_refusal(&refused.unwrap_err()));
    }
}
