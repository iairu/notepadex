//! Landlock (<https://docs.kernel.org/userspace-api/landlock.html>): a
//! process gives up what is not opened by a rule, for itself and all it
//! starts, without special rights.

use crate::proxy::Door;
use crate::{Access, Rules};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

mod network;

const VERSION: u32 = 1;
const RULE_PATH_BENEATH: libc::c_int = 1;

const RULE_NET_PORT: libc::c_int = 2;
/// From version 4 on.
const CONNECT_TCP: u64 = 1 << 1;

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
/// Making, removing and renaming, of every kind (bits 4 to 12).
const CHANGE_DIR: u64 = 0x1ff0;
/// Renaming from one folder to another, from version 2 on. Earlier ones
/// always refuse it.
const REFER: u64 = 1 << 13;
/// From version 3 on.
const TRUNCATE: u64 = 1 << 14;
/// Of the rights, those a rule about a file may have.
const FOR_FILES: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE;

/// From version 6 on: no abstract sockets of, and no signals to, programs
/// outside.
const SCOPES: u64 = 3;

#[repr(C)]
struct RulesetAttr {
    fs: u64,
    net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneathAttr {
    allowed: u64,
    parent: i32,
}

#[repr(C)]
struct NetPortAttr {
    allowed: u64,
    port: u64,
}

/// Landlock's version here, 0 without it.
fn version() -> i64 {
    static V: OnceLock<i64> = OnceLock::new();
    *V.get_or_init(|| {
        // SAFETY: asks for the version; no memory is involved.
        let v = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<RulesetAttr>(),
                0usize,
                VERSION,
            )
        };
        v.max(0)
    })
}

pub fn support() -> Result<(), String> {
    if version() > 0 {
        Ok(())
    } else {
        Err("This needs Linux 5.13 or later with Landlock turned on.".into())
    }
}

/// The rules as Landlock keeps them.
///
/// With `port`, that is the only one that may be connected to over TCP.
fn ruleset(rules: &Rules, port: Option<u16>) -> io::Result<OwnedFd> {
    let v = version();
    let mut handled = EXECUTE | WRITE_FILE | READ_FILE | READ_DIR | CHANGE_DIR;
    if v >= 2 {
        handled |= REFER;
    }
    if v >= 3 {
        handled |= TRUNCATE;
    }
    let attr = RulesetAttr {
        fs: handled,
        net: if port.is_some() { CONNECT_TCP } else { 0 },
        scoped: SCOPES,
    };
    let size: usize = match v {
        ..=3 => 8,
        4..=5 => 16,
        _ => 24,
    };
    // SAFETY: the structure is at least `size` bytes; the answer is a new
    // file descriptor (closed when a program starts) or an error.
    let set = unsafe {
        let fd = libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const attr,
            size,
            0u32,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd as i32)
    };
    for (path, access) in rules.openings().into_iter().flat_map(|o| o.trees) {
        // what cannot be opened for a rule stays closed
        let Ok(place) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
            .open(&path)
        else {
            continue;
        };
        let mut allowed = EXECUTE | READ_FILE | READ_DIR;
        if access == Access::Write {
            allowed = handled;
        }
        allowed &= handled;
        if !place.metadata()?.is_dir() {
            allowed &= FOR_FILES;
        }
        let rule = PathBeneathAttr {
            allowed,
            parent: place.as_raw_fd(),
        };
        // SAFETY: both descriptors are open, and the kernel only reads the
        // structure.
        let r = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                set.as_raw_fd(),
                RULE_PATH_BENEATH,
                &raw const rule,
                0u32,
            )
        };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    if let Some(port) = port {
        let rule = NetPortAttr {
            allowed: CONNECT_TCP,
            port: port.into(),
        };
        // SAFETY: as above.
        let r = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                set.as_raw_fd(),
                RULE_NET_PORT,
                &raw const rule,
                0u32,
            )
        };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(set)
}

pub fn sites_support() -> Result<(), String> {
    if network::own_works() || (version() >= 4 && network::FILTER_WORKS) {
        Ok(())
    } else {
        Err("This needs Linux 6.7 or later, or a system that lets programs have a network of their own (unprivileged user namespaces).".into())
    }
}

pub fn command(program: &Path, rules: &Rules, only: Option<&Door>) -> Result<Command, String> {
    command_with(program, rules, only, network::own_works())
}

fn command_with(
    program: &Path,
    rules: &Rules,
    only: Option<&Door>,
    own_network: bool,
) -> Result<Command, String> {
    let port = only.map(|d| d.port).filter(|_| !own_network);
    if port.is_some() {
        // (never half of it)
        sites_support()?;
        if version() < 4 {
            return Err("This needs Linux 6.7 or later.".into());
        }
    }
    let inside = only
        .filter(|_| own_network)
        .map(network::Inside::new)
        .transpose()
        .map_err(|e| format!("Cannot fence the program in: {e}"))?;
    let filter = port.map(|_| network::filter());
    let set = ruleset(rules, port).map_err(|e| format!("Cannot fence the program in: {e}"))?;
    let mut cmd = Command::new(program);
    // SAFETY: between fork and exec only plain system calls are made.
    unsafe {
        cmd.pre_exec(move || {
            // (before the files are closed: it writes to /proc)
            if let Some(i) = &inside {
                i.enter()?;
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(libc::SYS_landlock_restrict_self, set.as_raw_fd(), 0u32) != 0
            {
                return Err(io::Error::last_os_error());
            }
            filter.as_deref().map_or(Ok(()), network::install)
        });
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::{door, Client};

    /// What a limited program reaches, both ways to limit it.
    #[test]
    fn only_the_proxy_is_there() {
        let Ok(script) = std::process::Command::new("python3").arg("-V").output() else {
            return;
        };
        if !script.status.success() || version() == 0 {
            return;
        }
        let outside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let other = outside.local_addr().unwrap().port();
        let door = door(Client {
            key: "agents:only-the-proxy".into(),
            name: "x".into(),
        })
        .unwrap();
        let test = r#"
import socket, sys
door, other = int(sys.argv[1]), int(sys.argv[2])
def tries(name, f):
    try: f(); print(name, "yes")
    except OSError: print(name, "no")
def proxy():
    s = socket.create_connection(("127.0.0.1", door), 5)
    s.sendall(b"CONNECT a:1 HTTP/1.1\r\n\r\n")
    if b"407" not in s.recv(100): raise OSError()
tries("proxy", proxy)
tries("other", lambda: socket.create_connection(("127.0.0.1", other), 5))
def udp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.connect(("192.0.2.1", 53)); s.send(b"x")
tries("udp", udp)
def fast():
    s = socket.socket()
    s.sendto(b"x", 0x20000000, ("127.0.0.1", other))
tries("fast open", fast)
def mptcp():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM, 262)
    s.connect(("127.0.0.1", other))
tries("mptcp", mptcp)
def pair():
    a, b = socket.socketpair(); a.send(b"x"); b.recv(1)
tries("pair", pair)
"#;
        for own in [true, false] {
            if (own && !network::own_works()) || (!own && version() < 4) {
                println!("not here: {own}");
                continue;
            }
            let mut rules = Rules::default();
            rules.open(Path::new("/"), Access::Write);
            let mut cmd = command_with(Path::new("python3"), &rules, Some(&door), own).unwrap();
            let out = cmd
                .args(["-c", test, &door.port.to_string(), &other.to_string()])
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert_eq!(
                text,
                "proxy yes\nother no\nudp no\nfast open no\nmptcp no\npair yes\n",
                "own network: {own}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
