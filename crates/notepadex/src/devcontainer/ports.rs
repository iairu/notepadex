//! `forwardPorts`: a port of this computer that leads to one inside the
//! container, as VS Code's Ports has it. Each connection is a `docker exec`
//! that talks to the port there, so servers that listen on the container's
//! own localhost are reached as well, and nothing has to be published.

use nex_core::ssh::Server;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// One forwarded port.
pub struct Forward {
    pub local: u16,
    /// `localhost`, or another service of the Compose project.
    pub host: String,
    pub port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // the port is free again when this returns (in a moment: see
        // `listen`), so forwarding it anew gets the same one
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The ports forwarded, by container.
#[derive(Default)]
pub struct Ports {
    pub open: HashMap<Server, Vec<Forward>>,
}

/// `3000`, `"3000"` or `"db:5432"`.
pub fn parse(v: &Value) -> Option<(String, u16)> {
    match v {
        Value::Number(n) => Some(("localhost".into(), u16::try_from(n.as_u64()?).ok()?)),
        Value::String(s) => match s.rsplit_once(':') {
            Some((h, p)) => {
                let ok = !h.is_empty()
                    && h.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
                ok.then_some((h.to_string(), p.parse().ok()?))
            }
            None => Some(("localhost".into(), s.parse().ok()?)),
        },
        _ => None,
    }
    .filter(|(_, p)| *p != 0)
}

impl Ports {
    /// Forwards the ports of `list` for `server`, unless it is done. A
    /// port taken on this computer gets the next free one.
    pub fn start(&mut self, server: &Server, list: &[Value]) {
        if self.open.contains_key(server) {
            return;
        }
        let mut open: Vec<Forward> = Vec::new();
        for (host, port) in list.iter().filter_map(parse) {
            if open.iter().any(|f| f.host == host && f.port == port) {
                continue;
            }
            // the low ones are the administrator's
            let first = if port < 1024 { port + 8000 } else { port };
            let listener = (first..first.saturating_add(50))
                .find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok());
            let Some(listener) = listener else { continue };
            let Ok(at) = listener.local_addr() else {
                continue;
            };
            let stop = Arc::new(AtomicBool::new(false));
            let script = nex_core::there::relay_script(&host, port);
            let thread = {
                let (server, stop) = (server.clone(), stop.clone());
                std::thread::spawn(move || listen(listener, server, script, stop))
            };
            open.push(Forward {
                local: at.port(),
                host,
                port,
                stop,
                thread: Some(thread),
            });
        }
        self.open.insert(server.clone(), open);
    }

    pub fn stop(&mut self, server: &Server) {
        self.open.remove(server);
    }
}

fn listen(listener: TcpListener, server: Server, script: String, stop: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let (server, script, stop) = (server.clone(), script.clone(), stop.clone());
                std::thread::spawn(move || {
                    let _ = relay(stream, &server, &script, &stop);
                });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn pump(mut from: impl Read, mut to: impl Write) {
    let mut buf = [0u8; 32 * 1024];
    while let Ok(n) = from.read(&mut buf) {
        if n == 0 || to.write_all(&buf[..n]).is_err() || to.flush().is_err() {
            break;
        }
    }
}

fn relay(
    stream: TcpStream,
    server: &Server,
    script: &str,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    let mut child = nex_core::ssh::command(server, script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let up = stream.try_clone()?;
    std::thread::spawn(move || pump(up, stdin));
    let down = stream.try_clone()?;
    let done = std::thread::spawn(move || pump(stdout, down));
    while !done.is_finished() && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn port_numbers() {
        assert_eq!(parse(&json!(3000)), Some(("localhost".into(), 3000)));
        assert_eq!(parse(&json!("8080")), Some(("localhost".into(), 8080)));
        assert_eq!(parse(&json!("db:5432")), Some(("db".into(), 5432)));
        for bad in [
            json!(0),
            json!(70000),
            json!("a b:1"),
            json!("$(x):1"),
            json!("x"),
            json!(null),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }
}
