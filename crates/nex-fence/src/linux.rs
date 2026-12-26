//! Landlock (<https://docs.kernel.org/userspace-api/landlock.html>): a
//! process gives up what is not opened by a rule, for itself and all it
//! starts, without special rights.

use crate::proxy::Door;
use crate::rules::real;
use crate::{Access, Held, Rules};
use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

mod connects;
mod network;
mod there;

pub use there::main as there_main;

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
/// With `closed`, only `port` may be connected to over TCP (from version 4
/// on).
fn ruleset(rules: &Rules, closed: bool, port: Option<u16>) -> io::Result<OwnedFd> {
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
        net: if closed { CONNECT_TCP } else { 0 },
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

/// What starts programs for whoever asks over a socket, which Landlock does
/// not close: a mount namespace of its own puts something empty there.
struct Hidden {
    /// Folders, and files.
    places: Vec<(CString, bool)>,
    /// The display's socket (Wayland), which stays: the folders to make for
    /// it, and itself.
    display: Option<(Vec<CString>, CString)>,
    uids: String,
    gids: String,
}

impl Hidden {
    /// `names`: also what looks up the names of sites for whoever asks. A
    /// name can carry what a program wants to send.
    fn new(names: bool) -> Hidden {
        // SAFETY: plain calls without memory.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let mut places: Vec<PathBuf> = [
            // the desktop's services, systemd, keyrings
            "/run/user",
            "/run/docker.sock",
            "/run/containerd",
            "/run/crio",
            "/run/podman",
            "/run/libvirt",
            "/run/screen",
            "/run/tmux",
            // WSL: what starts programs of Windows, and Docker Desktop
            "/run/WSL",
            "/mnt/wsl/docker-desktop",
            "/mnt/wslg",
            // programs of an X server can type into each other
            "/tmp/.X11-unix",
            "/tmp/.ICE-unix",
        ]
        .map(PathBuf::from)
        .into();
        if names {
            let sockets = [
                "/run/systemd/resolve/io.systemd.Resolve",
                "/run/systemd/resolve/io.systemd.Resolve.Monitor",
                "/run/dbus/system_bus_socket",
                "/run/nscd/socket",
                "/run/avahi-daemon/socket",
            ];
            places.extend(sockets.map(PathBuf::from));
        }
        for name in ["tmux", "zellij"] {
            places.push(format!("/tmp/{name}-{uid}").into());
        }
        if let Some(h) = crate::places::home() {
            for p in [
                ".docker/desktop",
                ".docker/run",
                ".colima",
                ".local/share/containers/podman/machine",
            ] {
                places.push(h.join(p));
            }
        }
        for name in ["SSH_AUTH_SOCK", "XDG_RUNTIME_DIR", "TMUX_TMPDIR"] {
            places.extend(std::env::var_os(name).map(PathBuf::from));
        }
        let text = |p: &Path| CString::new(p.as_os_str().as_bytes()).ok();
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let display = runtime.and_then(|dir| {
            let socket = dir.join(std::env::var_os("WAYLAND_DISPLAY")?);
            // (elsewhere it is not hidden)
            if !socket.starts_with("/run/user") || !socket.exists() {
                return None;
            }
            let up = socket.ancestors().skip(1);
            let mut dirs: Vec<_> = up
                .take_while(|p| *p != Path::new("/run/user"))
                .filter_map(text)
                .collect();
            dirs.reverse();
            Some((dirs, text(&socket)?))
        });
        places.retain(|p| p.is_absolute() && p.parent().is_some());
        let mut places: Vec<PathBuf> = places.iter().filter_map(|p| real(p)).collect();
        // (what is in a hidden folder is gone with it)
        places.sort();
        places.dedup_by(|b, a| b.starts_with(a));
        // a home folder or all temporary files are too much to lose
        let kept = [crate::places::home(), Some(std::env::temp_dir())];
        let kept: Vec<PathBuf> = kept.into_iter().flatten().collect();
        places.retain(|p| !kept.iter().any(|k| k.starts_with(p)));
        Hidden {
            places: places
                .iter()
                .filter_map(|p| Some((text(p)?, p.is_dir())))
                .collect(),
            display,
            uids: format!("{uid} {uid} 1"),
            gids: format!("{gid} {gid} 1"),
        }
    }

    /// Hides them from this process and what it starts.
    ///
    /// # Safety
    /// Only between fork and exec: it makes plain system calls only.
    unsafe fn hide(&self) -> bool {
        if libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) != 0 {
            return false;
        }
        let write = |file: &CStr, text: &str| {
            let fd = libc::open(file.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
            let n = libc::write(fd, text.as_ptr().cast(), text.len());
            libc::close(fd);
            n == text.len() as isize
        };
        // the user stays who they are
        let _ = write(c"/proc/self/setgroups", "deny");
        if !write(c"/proc/self/uid_map", &self.uids) || !write(c"/proc/self/gid_map", &self.gids) {
            return false;
        }
        let mount = |from: &CStr, to: &CStr, kind: *const libc::c_char, flags: libc::c_ulong| {
            libc::mount(from.as_ptr(), to.as_ptr(), kind, flags, std::ptr::null()) == 0
        };
        let none = std::ptr::null();
        let private = libc::MS_REC | libc::MS_PRIVATE;
        if !mount(c"none", c"/", none, private) {
            return false;
        }
        let display = self.display.as_ref().map(|(dirs, socket)| {
            let fd = libc::open(socket.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            (dirs, socket, fd)
        });
        for (place, folder) in &self.places {
            let done = if *folder {
                let flags = libc::MS_NOSUID | libc::MS_NODEV;
                mount(c"tmpfs", place, c"tmpfs".as_ptr(), flags)
            } else {
                mount(c"/dev/null", place, none, libc::MS_BIND)
            };
            if !done {
                return false;
            }
        }
        if let Some((dirs, socket, fd)) = display {
            for d in dirs {
                libc::mkdir(d.as_ptr(), 0o700);
            }
            let flags = libc::O_CREAT | libc::O_WRONLY | libc::O_CLOEXEC;
            libc::close(libc::open(socket.as_ptr(), flags, 0o600));
            // (without it, programs with windows do not start)
            let mut from = *b"/proc/self/fd/\0\0\0\0\0\0\0\0\0\0\0\0";
            let mut digits = [0u8; 10];
            let (mut n, mut left) = (0, fd.max(0));
            while n == 0 || left > 0 {
                digits[n] = b'0' + (left % 10) as u8;
                (n, left) = (n + 1, left / 10);
            }
            for i in 0..n {
                from[14 + i] = digits[n - 1 - i];
            }
            if let Ok(from) = CStr::from_bytes_until_nul(&from) {
                mount(from, socket, none, libc::MS_BIND);
            }
            libc::close(fd);
        }
        true
    }
}

/// Whether this system lets [`Hidden`] hide something. Ubuntu, for one, does
/// not allow it to programs it does not know.
pub fn hides() -> bool {
    static HIDES: OnceLock<bool> = OnceLock::new();
    *HIDES.get_or_init(|| {
        let hidden = Hidden::new(false);
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", ":"]);
        // SAFETY: between fork and exec only plain system calls are made.
        unsafe {
            cmd.pre_exec(move || {
                if hidden.hide() {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(libc::EPERM))
                }
            });
        }
        cmd.status().is_ok_and(|s| s.success())
    })
}

pub fn sites_support() -> Result<(), String> {
    if network::own_works() || (version() >= 4 && network::FILTER_WORKS) {
        Ok(())
    } else {
        Err("This needs Linux 6.7 or later, or a system that lets programs have a network of their own (unprivileged user namespaces).".into())
    }
}

/// Whether a terminal can be limited for others ([`crate::Guest`]).
pub fn guest_support() -> Result<(), String> {
    if network::FILTER_WORKS {
        Ok(())
    } else {
        Err("This needs an x64 or ARM64 processor.".into())
    }
}

/// Whether a project's code can be limited to some sites.
pub fn code_sites_support() -> Result<(), String> {
    if connects::works() {
        Ok(())
    } else {
        Err("This system does not let NotepadEX decide about the connections of other programs (seccomp and pidfd_getfd).".into())
    }
}

/// Whether a program that is made to get around the limit on sites fails,
/// too.
pub fn code_sites_hold() -> bool {
    version() >= 4 && connects::itself()
}

/// What a project's code may connect to: this computer, where the proxy is,
/// and the addresses among its sites.
fn may(door: &Door) -> connects::May {
    let door = door.clone();
    std::sync::Arc::new(move |ip, port| crate::sites::is_here(ip) || door.lets(ip, port))
}

pub fn command(
    program: &Path,
    rules: &Rules,
    only: Option<&Door>,
    held: Held,
) -> Result<Command, String> {
    command_with(program, rules, only, network::own_works(), held)
}

fn cannot<T>(r: io::Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("Cannot fence the program in: {e}"))
}

fn command_with(
    program: &Path,
    rules: &Rules,
    only: Option<&Door>,
    own_network: bool,
    held: Held,
) -> Result<Command, String> {
    let hostile = held == Held::Code;
    let guest = held == Held::Guest;
    if guest {
        guest_support()?;
    }
    // (its programs talk to each other and to NotepadEX over the network)
    let asks = only
        .filter(|_| hostile)
        .map(|d| code_sites_support().and_then(|_| cannot(connects::Asks::new(may(d)))))
        .transpose()?;
    let names = only.is_some();
    let only = only.filter(|_| !hostile);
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
        .map(|d| cannot(network::Inside::new(d)))
        .transpose()?;
    let filter = port.map(|_| network::filter(network::Asked::Nothing));
    let no_files = guest.then(network::no_socket_files);
    // (closed to the program itself, where NotepadEX connects for it)
    let closed = port.is_some() || (asks.is_some() && connects::itself());
    let set = cannot(ruleset(rules, closed, port))?;
    let mut cmd = Command::new(program);
    let hidden = (hostile && hides()).then(|| Hidden::new(names));
    if hostile {
        cmd.env_remove("DISPLAY").env_remove("TMUX");
    }
    // SAFETY: between fork and exec only plain system calls are made.
    unsafe {
        cmd.pre_exec(move || {
            // (Landlock allows no mounts after it)
            if hidden.as_ref().is_some_and(|h| !h.hide()) {
                return Err(io::Error::from_raw_os_error(libc::EPERM));
            }
            // (before the files are closed: it writes to /proc)
            if let Some(i) = &inside {
                i.enter()?;
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(libc::SYS_landlock_restrict_self, set.as_raw_fd(), 0u32) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if let Some(a) = &asks {
                a.install()?;
            }
            // (both count)
            for f in [&filter, &no_files].into_iter().flatten() {
                network::install(f)?;
            }
            Ok(())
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
        let ways = [true, false].map(|own| [Held::Program, Held::Guest].map(|h| (own, h)));
        for (own, held) in ways.into_iter().flatten() {
            if (own && !network::own_works()) || (!own && version() < 4) {
                println!("not here: {own}");
                continue;
            }
            let mut rules = Rules::default();
            rules.open(Path::new("/"), Access::Write);
            let mut cmd =
                command_with(Path::new("python3"), &rules, Some(&door), own, held).unwrap();
            let out = cmd
                .args(["-c", test, &door.port.to_string(), &other.to_string()])
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert_eq!(
                text,
                "proxy yes\nother no\nudp no\nfast open no\nmptcp no\npair yes\n",
                "own network: {own}, {held:?}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// A project's code reaches this computer, itself included, and is
    /// reached; the rest is asked about.
    #[test]
    fn code_reaches_this_computer_only() {
        let python = std::process::Command::new("python3").arg("-V").output();
        if python.is_err() || version() == 0 || code_sites_support().is_err() {
            println!("not here");
            return;
        }
        let outside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let other = outside.local_addr().unwrap().port();
        let id = "/code-reaches-this-computer-only";
        let key = crate::key(crate::Kind::Code, id);
        crate::set_code_sites(id, Some(vec!["192.0.2.7:81".into()]));
        let door = door(Client {
            key,
            name: "x".into(),
        })
        .unwrap();
        let test = r#"
import os, socket, subprocess, sys, threading
other = int(sys.argv[1])
def tries(name, f):
    try: f(); print(name, "yes", flush=True)
    except PermissionError: print(name, "no", flush=True)
    except OSError as e: print(name, "no answer", flush=True)
def to(host, port, family=socket.AF_INET, wait=5):
    s = socket.socket(family)
    s.settimeout(wait)
    s.connect((host, port))
tries("other", lambda: to("127.0.0.1", other))
def itself():
    l = socket.create_server(("127.0.0.1", 0))
    s = socket.socket(); s.connect(l.getsockname())
    a, _ = l.accept(); s.sendall(b"x"); assert a.recv(1) == b"x"
tries("itself", itself)
t = threading.Thread(target=lambda: tries("a thread", itself)); t.start(); t.join()
tries("internet", lambda: to("192.0.2.1", 443))
tries("internet, waiting", lambda: to("192.0.2.1", 443, wait=None))
def mapped():
    try: socket.socket(socket.AF_INET6).close()
    except OSError: raise PermissionError() # no such addresses here
    to("::ffff:192.0.2.1", 443, socket.AF_INET6)
tries("mapped", mapped)
tries("a site", lambda: to("192.0.2.7", 81, wait=0.2))
tries("its other port", lambda: to("192.0.2.7", 82, wait=0.2))
def udp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.sendto(b"x", ("192.0.2.1", 53))
tries("udp", udp)
def fast():
    s = socket.socket(); s.sendto(b"x", 0x20000000, ("127.0.0.1", other))
tries("fast open", fast)
def file():
    p = "/tmp/nex-connects-%d" % os.getpid()
    l = socket.socket(socket.AF_UNIX); l.bind(p); l.listen()
    s = socket.socket(socket.AF_UNIX); s.connect(p); os.unlink(p)
tries("a file", file)
out = subprocess.run([sys.executable, "-c", "import socket; socket.create_connection(('192.0.2.1', 80))"], capture_output=True)
print("its program", "no" if b"PermissionError" in out.stderr else out.stderr)
# and it is reached
l = socket.create_server(("127.0.0.1", 0))
print("port", l.getsockname()[1], flush=True)
l.accept()[0].sendall(b"hello")
"#;
        let mut rules = Rules::default();
        rules.open(Path::new("/"), Access::Write);
        let mut cmd = command(Path::new("python3"), &rules, Some(&door), Held::Code).unwrap();
        cmd.args(["-c", test, &other.to_string()])
            .stdout(std::process::Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        let mut said = Vec::new();
        for l in std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap())) {
            let l = l.unwrap();
            if let Some(port) = l.strip_prefix("port ") {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port.parse().unwrap()));
                let mut text = String::new();
                std::io::Read::read_to_string(s.as_mut().unwrap(), &mut text).unwrap();
                assert_eq!(text, "hello");
                break;
            }
            said.push(l);
        }
        assert!(child.wait().unwrap().success());
        let want = [
            "other yes",
            "itself yes",
            "a thread yes",
            "internet no",
            "internet, waiting no",
            "mapped no",
            "a site no answer",
            "its other port no",
            "udp no",
            "fast open no",
            "a file yes",
            "its program no",
        ];
        assert_eq!(said, want);
    }
}
