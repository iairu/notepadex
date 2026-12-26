//! What a project's own code connects to: programs on this computer, as its
//! tests and debuggers do, and the user's sites. The proxy is on this
//! computer too, so most programs need nothing else.
//!
//! A network of its own ([`super::network`]) would cut such a program off
//! from NotepadEX and the browser. Instead a filter hands every `connect`
//! to NotepadEX, which reads the address, and connects the program's socket
//! itself when it may go there: the program cannot change the address
//! between the two (<https://man7.org/linux/man-pages/man2/seccomp_unotify.2.html>).
//! Sockets that are files are left to the program. From Linux 6.7 on,
//! Landlock closes TCP to the program itself, so one that puts another
//! socket in the place of such a file gets nowhere.
//!
//! Docker does not let the programs in a container take over the sockets of
//! others. There the program connects itself after it was asked about, which
//! one that means harm can use to go elsewhere.

use super::network::{check, filter, receive, send, Asked};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, OnceLock};

use libc::{c_int, sock_filter};

/// Whether the program may connect there. It notes what it refuses.
pub type May = Arc<dyn Fn(IpAddr, u16) -> bool + Send + Sync>;

const NEW_LISTENER: libc::c_ulong = 1 << 3;
/// From Linux 5.19 on: a signal does not break off what NotepadEX does.
const WAIT_KILLABLE: libc::c_ulong = 1 << 5;
const SET_MODE_FILTER: libc::c_uint = 1;
const CONTINUE: u32 = 1;

const RECV: u32 = 0xc050_2100;
const SEND: u32 = 0xc018_2101;
const ID_VALID: u32 = 0x4008_2102;

/// `struct seccomp_notif`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Call {
    id: u64,
    /// The thread.
    pid: u32,
    flags: u32,
    number: c_int,
    arch: u32,
    at: u64,
    args: [u64; 6],
}

/// `struct seccomp_notif_resp`.
#[repr(C)]
struct Answer {
    id: u64,
    value: i64,
    error: i32,
    flags: u32,
}

/// What a program does to have its connections asked about.
pub struct Asks {
    filter: Vec<sock_filter>,
    /// Where it sends the descriptor the questions come from.
    to: UnixStream,
}

impl Asks {
    pub fn new(may: May) -> io::Result<Asks> {
        Asks::with(may, itself())
    }

    /// `takes`: this process makes the connections.
    fn with(may: May, takes: bool) -> io::Result<Asks> {
        let (from, to) = UnixStream::pair()?;
        std::thread::Builder::new().spawn(move || {
            // one for each start of the command, until that is dropped
            while let Some((_, questions)) = receive(&from) {
                let may = may.clone();
                let _ = std::thread::Builder::new()
                    .spawn(move || answer(&questions.into(), &may, takes));
            }
        })?;
        Ok(Asks {
            filter: filter(Asked::Connections),
            to,
        })
    }

    /// Between fork and exec, after `PR_SET_NO_NEW_PRIVS`: only plain system
    /// calls.
    pub fn install(&self) -> io::Result<()> {
        let program = libc::sock_fprog {
            len: self.filter.len() as u16,
            filter: self.filter.as_ptr().cast_mut(),
        };
        // SAFETY: the kernel only reads the filter, which is as long as
        // said, and gives a new descriptor.
        let load = |flags: libc::c_ulong| unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                SET_MODE_FILTER,
                flags,
                &raw const program,
            ) as c_int
        };
        let fd =
            check(load(NEW_LISTENER | WAIT_KILLABLE)).or_else(|_| check(load(NEW_LISTENER)))?;
        let sent = send(&self.to, fd);
        // SAFETY: the descriptor is this function's own.
        unsafe { libc::close(fd) };
        sent
    }
}

/// Answers the questions of a program and all that it starts, until they
/// have ended.
fn answer(questions: &Arc<OwnedFd>, may: &May, takes: bool) {
    loop {
        let mut wait = libc::pollfd {
            fd: questions.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let mut call = Call::default();
        // SAFETY: the structures live through the calls and have the size
        // the numbers of the calls say.
        unsafe {
            if libc::poll(&raw mut wait, 1, -1) < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            }
            if wait.revents & libc::POLLIN == 0 {
                return;
            }
            if libc::ioctl(questions.as_raw_fd(), RECV as _, &raw mut call) < 0 {
                // (the one that asked was ended)
                continue;
            }
        }
        match Connect::of(questions, &call, takes) {
            Err(e) => reply(questions, &call, Err(e)),
            Ok(None) => go_on(questions, &call),
            Ok(Some(c)) if c.socket.is_none() => match c.check(may) {
                Ok(()) => go_on(questions, &call),
                Err(e) => reply(questions, &call, Err(e)),
            },
            Ok(Some(c)) if !c.waits() => reply(questions, &call, c.run(may)),
            Ok(Some(c)) => {
                let (questions, may) = (questions.clone(), may.clone());
                let run = move || reply(&questions, &call, c.run(&may));
                // (out of threads: the program is told so by the kernel
                // when this descriptor closes)
                let _ = std::thread::Builder::new().spawn(run);
            }
        }
    }
}

fn respond(questions: &OwnedFd, answer: &Answer) {
    // SAFETY: the kernel only reads the structure. That the program has
    // ended meanwhile is no error here.
    unsafe { libc::ioctl(questions.as_raw_fd(), SEND as _, &raw const *answer) };
}

fn reply(questions: &OwnedFd, call: &Call, result: io::Result<()>) {
    let error = result.err().map_or(0, |e| {
        -e.raw_os_error().filter(|e| *e > 0).unwrap_or(libc::EACCES)
    });
    respond(
        questions,
        &Answer {
            id: call.id,
            value: 0,
            error,
            flags: 0,
        },
    );
}

/// Lets the program make the call itself.
fn go_on(questions: &OwnedFd, call: &Call) {
    respond(
        questions,
        &Answer {
            id: call.id,
            value: 0,
            error: 0,
            flags: CONTINUE,
        },
    );
}

/// A connection over the internet's protocols that was asked for.
struct Connect {
    /// The program's own socket, where it can be had.
    socket: Option<OwnedFd>,
    /// A copy that the program cannot change.
    address: Address,
    length: u32,
}

#[repr(C, align(8))]
struct Address([u8; 128]);

impl Connect {
    /// `None` when it is about another kind of socket.
    fn of(questions: &OwnedFd, call: &Call, takes: bool) -> io::Result<Option<Connect>> {
        let refuse = |e: c_int| io::Error::from_raw_os_error(e);
        let socket = takes.then(|| Self::socket(questions, call)).transpose()?;
        if let Some(s) = &socket {
            let family = option(s, libc::SO_DOMAIN)?;
            if family != libc::AF_INET && family != libc::AF_INET6 {
                return Ok(None);
            }
        }
        let length = call.args[2] as u32;
        let mut address = Address([0; 128]);
        if length as usize > address.0.len() {
            return Err(refuse(libc::EINVAL));
        }
        let here = libc::iovec {
            iov_base: address.0.as_mut_ptr().cast(),
            iov_len: length as usize,
        };
        let there = libc::iovec {
            iov_base: call.args[1] as *mut _,
            iov_len: length as usize,
        };
        // SAFETY: the buffer here has the length said; what is there is the
        // other process's memory, which the kernel looks after.
        let n = unsafe { libc::process_vm_readv(call.pid as _, &here, 1, &there, 1, 0) };
        if n != length as isize {
            return Err(refuse(libc::EFAULT));
        }
        still_there(questions, call)?;
        // (by its address, when the socket is not to be had)
        if socket.is_none() && length >= 2 {
            let family = c_int::from(u16::from_ne_bytes([address.0[0], address.0[1]]));
            if family != libc::AF_INET && family != libc::AF_INET6 {
                return Ok(None);
            }
        }
        Ok(Some(Connect {
            socket,
            address,
            length,
        }))
    }

    /// The socket that the call is about.
    fn socket(questions: &OwnedFd, call: &Call) -> io::Result<OwnedFd> {
        let status = std::fs::read_to_string(format!("/proc/{}/status", call.pid))?;
        let process: c_int = (status.lines())
            .find_map(|l| l.strip_prefix("Tgid:")?.trim().parse().ok())
            .ok_or_else(|| io::Error::from_raw_os_error(libc::ESRCH))?;
        // SAFETY: new descriptors of this process's own, or errors.
        unsafe {
            let fd = check(libc::syscall(libc::SYS_pidfd_open, process, 0) as c_int)?;
            let process = OwnedFd::from_raw_fd(fd);
            // (or its number is another program's by now)
            still_there(questions, call)?;
            let fd = libc::syscall(
                libc::SYS_pidfd_getfd,
                process.as_raw_fd(),
                call.args[0] as c_int,
                0,
            );
            Ok(OwnedFd::from_raw_fd(check(fd as c_int)?))
        }
    }

    /// Whether connecting holds up who does it.
    fn waits(&self) -> bool {
        self.socket.as_ref().is_some_and(|s| {
            // SAFETY: a plain call.
            let flags = unsafe { libc::fcntl(s.as_raw_fd(), libc::F_GETFL) };
            flags & libc::O_NONBLOCK == 0
        })
    }

    /// An error when it may not go there.
    fn check(&self, may: &May) -> io::Result<()> {
        match place(&self.address.0[..self.length as usize])? {
            Some((ip, port)) if !may(ip, port) => Err(io::Error::from_raw_os_error(libc::EACCES)),
            _ => Ok(()),
        }
    }

    fn run(&self, may: &May) -> io::Result<()> {
        self.check(may)?;
        let Some(socket) = &self.socket else {
            return Err(io::Error::from_raw_os_error(libc::EACCES));
        };
        // SAFETY: the address is as long as said.
        let r = unsafe {
            let at = self.address.0.as_ptr().cast();
            libc::connect(socket.as_raw_fd(), at, self.length)
        };
        check(r).map(|_| ())
    }
}

/// The address and the port in a `sockaddr`. `None`: it ends a connection.
fn place(a: &[u8]) -> io::Result<Option<(IpAddr, u16)>> {
    let bad = |e: c_int| Err(io::Error::from_raw_os_error(e));
    let Some(family) = a.first_chunk::<2>() else {
        return bad(libc::EINVAL);
    };
    let port = || u16::from_be_bytes([a[2], a[3]]);
    match c_int::from(u16::from_ne_bytes(*family)) {
        libc::AF_UNSPEC => Ok(None),
        libc::AF_INET if a.len() >= 16 => {
            let ip: [u8; 4] = a[4..8].try_into().unwrap_or_default();
            Ok(Some((Ipv4Addr::from(ip).into(), port())))
        }
        libc::AF_INET6 if a.len() >= 24 => {
            let ip: [u8; 16] = a[8..24].try_into().unwrap_or_default();
            Ok(Some((Ipv6Addr::from(ip).into(), port())))
        }
        libc::AF_INET | libc::AF_INET6 => bad(libc::EINVAL),
        _ => bad(libc::EAFNOSUPPORT),
    }
}

/// An error when the one that asked is gone.
fn still_there(questions: &OwnedFd, call: &Call) -> io::Result<()> {
    // SAFETY: the kernel only reads the number.
    check(unsafe { libc::ioctl(questions.as_raw_fd(), ID_VALID as _, &raw const call.id) })
        .map(|_| ())
}

fn option(socket: &OwnedFd, name: c_int) -> io::Result<c_int> {
    let mut value: c_int = 0;
    let mut size = size_of::<c_int>() as libc::socklen_t;
    // SAFETY: the value has the size said.
    check(unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            name,
            (&raw mut value).cast(),
            &raw mut size,
        )
    })?;
    Ok(value)
}

/// Whether it works on this system, one way or the other.
pub fn works() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    itself() || *WORKS.get_or_init(|| super::network::FILTER_WORKS && tried(false).unwrap_or(false))
}

/// Whether this process can make the connections of others: tried once, with
/// a real one.
pub fn itself() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| super::network::FILTER_WORKS && tried(true).unwrap_or(false))
}

fn tried(takes: bool) -> io::Result<bool> {
    use std::os::unix::process::CommandExt;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let may: May = Arc::new(move |ip, p| ip.is_loopback() && p == port);
    let asks = Asks::with(may, takes)?;
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", ":"]);
    // SAFETY: between fork and exec only plain system calls are made, with
    // a structure that is zeroed as documented.
    unsafe {
        cmd.pre_exec(move || {
            check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))?;
            asks.install()?;
            let connect = |port: u16| {
                let mut a: libc::sockaddr_in = std::mem::zeroed();
                a.sin_family = libc::AF_INET as _;
                a.sin_port = port.to_be();
                a.sin_addr.s_addr = u32::from_ne_bytes([127, 0, 0, 1]);
                let kind = libc::SOCK_STREAM | libc::SOCK_CLOEXEC;
                let s = check(libc::socket(libc::AF_INET, kind, 0))?;
                let size = size_of_val(&a) as libc::socklen_t;
                check(libc::connect(s, (&raw const a).cast(), size))
            };
            connect(port)?;
            match connect(port ^ 1) {
                Err(e) if e.raw_os_error() == Some(libc::EACCES) => Ok(()),
                _ => Err(io::Error::from_raw_os_error(libc::EPERM)),
            }
        });
    }
    Ok(cmd.status()?.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also where the sockets of others are not to be had.
    #[test]
    fn both_ways_ask() {
        let there = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(":")
            .status();
        if !super::super::network::FILTER_WORKS || there.is_err() {
            return;
        }
        for takes in [true, false] {
            match tried(takes) {
                Ok(worked) => assert!(worked, "{takes}"),
                Err(e) => println!("not here ({takes}): {e}"),
            }
        }
    }

    #[test]
    fn places() {
        let mut a = vec![0u8; 16];
        a[..2].copy_from_slice(&(libc::AF_INET as u16).to_ne_bytes());
        a[2..8].copy_from_slice(&[0, 80, 127, 0, 0, 1]);
        let here = (IpAddr::from([127, 0, 0, 1]), 80);
        assert_eq!(place(&a).unwrap(), Some(here));
        assert!(place(&a[..8]).is_err());
        assert!(place(&[]).is_err());
        a[..2].copy_from_slice(&(libc::AF_INET6 as u16).to_ne_bytes());
        assert!(place(&a).is_err());
        a[..2].copy_from_slice(&(libc::AF_UNSPEC as u16).to_ne_bytes());
        assert_eq!(place(&a).unwrap(), None);
    }
}
