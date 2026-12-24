//! A database server reached through SSH.
//!
//! The system's own `ssh` makes the connection, as everywhere in NotepadEX
//! (`nex_core::ssh`): `~/.ssh/config`, keys, the agent and `known_hosts`
//! work as in a terminal. A port of this computer stands in for the
//! database server, and each connection to it is an `ssh -W` of its own: it
//! ends with its connection, also when NotepadEX is killed.

use crate::{Config, Error, Result};
use nex_core::ssh::{self, Server};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Why `ssh` ended without a connection.
#[derive(Debug, Clone, Default)]
pub struct Failure {
    pub message: String,
    /// The login was refused: a password may help.
    pub refused: bool,
}

pub struct Tunnel {
    pub port: u16,
    /// How the last connection ended.
    outcome: Arc<Mutex<Option<std::result::Result<(), Failure>>>>,
    closed: Arc<AtomicBool>,
}

impl Tunnel {
    /// The tunnel a connection needs; `None`: it goes there directly.
    pub fn open(config: &Config) -> Result<Option<Tunnel>> {
        let Some(server) = config.ssh_server()? else {
            return Ok(None);
        };
        let io = |e: std::io::Error| Error::new(format!("The SSH tunnel could not start: {e}"));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(io)?;
        let port = listener.local_addr().map_err(io)?.port();
        let target = target(config);
        let outcome = Arc::new(Mutex::new(None));
        let closed = Arc::new(AtomicBool::new(false));
        let (o, c) = (outcome.clone(), closed.clone());
        std::thread::Builder::new()
            .name("database ssh".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if c.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(stream) = stream else { continue };
                    let (server, target, o) = (server.clone(), target.clone(), o.clone());
                    std::thread::spawn(move || {
                        let ended = carry(&server, &target, &stream);
                        *o.lock().unwrap_or_else(|e| e.into_inner()) = Some(ended);
                        let _ = stream.shutdown(Shutdown::Both);
                    });
                }
            })
            .map_err(io)?;
        Ok(Some(Tunnel {
            port,
            outcome,
            closed,
        }))
    }

    /// Why a connection that just broke did, when `ssh` was the reason: it
    /// says so a moment later.
    pub fn failure(&self) -> Option<Failure> {
        for _ in 0..60 {
            let ended = self.outcome.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(o) = &*ended {
                return o.clone().err();
            }
            drop(ended);
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // wakes the thread that waits for connections
        let _ = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, self.port).into(),
            Duration::from_secs(1),
        );
    }
}

/// The database server, as the SSH server sees it.
fn target(config: &Config) -> String {
    let host = config.address().host.trim_matches(['[', ']']);
    match host {
        "" => format!("localhost:{}", config.port()),
        h if h.contains(':') => format!("[{h}]:{}", config.port()),
        h => format!("{h}:{}", config.port()),
    }
}

fn arguments(server: &Server, target: &str, password: bool) -> Vec<String> {
    let mut a = ssh::options(server, password, false);
    a.extend(["-W".into(), target.into(), "--".into()]);
    a.push(server.host.clone());
    a
}

/// Carries what goes over `stream` to `target`, through `ssh`, until
/// either side ends.
fn carry(server: &Server, target: &str, stream: &TcpStream) -> std::result::Result<(), Failure> {
    let mut cmd = Command::new(ssh::ssh_program());
    cmd.args(arguments(server, target, ssh::password(server).is_some()))
        .envs(ssh::askpass_env(server))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let plain = |message: String| Failure {
        message,
        refused: false,
    };
    let mut child = cmd.spawn().map_err(|e| plain(ssh::cannot_start(&e)))?;
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut to), Some(mut from), Some(mut said)) = pipes else {
        return Err(plain("ssh could not start.".into()));
    };
    let (Ok(mut read), Ok(mut write)) = (stream.try_clone(), stream.try_clone()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(plain("The SSH tunnel broke.".into()));
    };
    let _ = stream.set_nodelay(true);
    let said = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut said).take(64 * 1024).read_to_end(&mut text);
        // what comes after that must not block it
        let _ = std::io::copy(&mut said, &mut std::io::sink());
        String::from_utf8_lossy(&text).into_owned()
    });
    let up = std::thread::spawn(move || {
        let _ = pass(&mut read, &mut to);
        // closing its input ends `ssh`
    });
    let came = pass(&mut from, &mut write);
    // the server is done, or `ssh` is; this ends the other direction
    let _ = stream.shutdown(Shutdown::Both);
    let _ = up.join();
    let ended = end(&mut child);
    let said = said.join().unwrap_or_default();
    if came > 0 || ended == Some(true) {
        return Ok(());
    }
    let (message, refused) = ssh::explain(&said, "The SSH connection failed.");
    Err(Failure { message, refused })
}

/// Copies until an end or an error; gives how much went over.
fn pass(from: &mut impl Read, to: &mut impl Write) -> u64 {
    let mut buf = vec![0u8; 64 * 1024];
    let mut all = 0;
    loop {
        match from.read(&mut buf) {
            Ok(0) => return all,
            Ok(n) => {
                if to.write_all(&buf[..n]).and_then(|()| to.flush()).is_err() {
                    return all;
                }
                all += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return all,
        }
    }
}

/// Waits a little for `ssh` to end by itself, then ends it. Whether it
/// went well, when it said so itself.
fn end(child: &mut std::process::Child) -> Option<bool> {
    for _ in 0..40 {
        match child.try_wait() {
            Ok(Some(s)) => return Some(s.success()),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    #[test]
    fn what_ssh_is_asked_for() {
        let c = |host: &str, port| Config {
            kind: Kind::Postgres,
            host: host.into(),
            port,
            ..Default::default()
        };
        assert_eq!(target(&c("", 0)), "localhost:5432");
        assert_eq!(target(&c("db.internal", 6000)), "db.internal:6000");
        assert_eq!(target(&c("::1", 0)), "[::1]:5432");
        assert_eq!(target(&c("[::1]", 0)), "[::1]:5432");
        let s = Server::parse("ann@bastion:2222").unwrap();
        let a = arguments(&s, "db:5432", false).join(" ");
        assert!(a.ends_with("-p 2222 -l ann -W db:5432 -- bastion"), "{a}");
        assert!(a.contains("BatchMode=yes"));
    }
}
