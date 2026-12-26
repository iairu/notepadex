//! Two ways to leave a program only the proxy ([`crate::proxy`]).
//!
//! The better one is a network of its own, in which nothing is but a socket
//! that NotepadEX answers. It needs a user namespace, which some systems
//! (Ubuntu since 23.10) do not let every program have.
//!
//! There, Landlock closes all TCP ports but the proxy's, and a filter all
//! sockets that are not TCP. Landlock knows ports, not addresses: a server
//! elsewhere that listens on the proxy's port, which is another one each
//! time, could be reached by a program that is made to do that.

use crate::proxy::Door;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::OnceLock;

use libc::{c_int, sock_filter};

pub(super) fn check(r: c_int) -> io::Result<c_int> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r)
    }
}

/// Texts for `/proc`, made before the program is forked.
struct Maps {
    user: Vec<u8>,
    group: Vec<u8>,
}

impl Maps {
    /// The user and the group stay who they are.
    fn new() -> Maps {
        // SAFETY: plain calls.
        let (u, g) = unsafe { (libc::geteuid(), libc::getegid()) };
        Maps {
            user: format!("{u} {u} 1").into_bytes(),
            group: format!("{g} {g} 1").into_bytes(),
        }
    }

    /// Moves this process into a network of its own, where only `lo` is.
    /// Only plain system calls: it runs between fork and exec.
    fn unshare(&self) -> io::Result<()> {
        // SAFETY: the paths end in 0, the buffers are as long as said, and
        // the structure is zeroed as documented.
        unsafe {
            check(libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET))?;
            for (file, text) in [
                (c"/proc/self/setgroups", &b"deny"[..]),
                (c"/proc/self/uid_map", &self.user[..]),
                (c"/proc/self/gid_map", &self.group[..]),
            ] {
                let fd = check(libc::open(file.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC))?;
                let n = libc::write(fd, text.as_ptr().cast(), text.len());
                let e = io::Error::last_os_error();
                libc::close(fd);
                if n != text.len() as isize {
                    return Err(e);
                }
            }
            let s = check(libc::socket(
                libc::AF_INET,
                libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
                0,
            ))?;
            let mut lo: libc::ifreq = std::mem::zeroed();
            lo.ifr_name[0] = b'l' as _;
            lo.ifr_name[1] = b'o' as _;
            lo.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as _;
            let r = check(libc::ioctl(s, libc::SIOCSIFFLAGS as _, &raw const lo));
            libc::close(s);
            r.map(|_| ())
        }
    }
}

/// Whether a program can have a network of its own here: tried once.
pub fn own_works() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        let maps = Maps::new();
        // SAFETY: the new process makes only system calls and ends.
        unsafe {
            let pid = libc::fork();
            if pid == 0 {
                libc::_exit(c_int::from(maps.unshare().is_err()));
            }
            let mut status = 0;
            while pid > 0 && libc::waitpid(pid, &mut status, 0) < 0 {
                if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                    return false;
                }
            }
            pid > 0 && libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
        }
    })
}

/// What a program does to get into a network of its own.
pub struct Inside {
    maps: Maps,
    port: u16,
    /// Where it sends the socket that NotepadEX answers.
    to: UnixStream,
}

#[repr(C, align(8))]
struct Control([u8; 64]);

impl Inside {
    pub fn new(door: &Door) -> io::Result<Inside> {
        let (from, to) = UnixStream::pair()?;
        let (own, port) = (door.clone(), door.port);
        std::thread::Builder::new().spawn(move || {
            // one for each start of the command, until that is dropped
            while let Some((pid, listener)) = receive(&from) {
                let door = own.clone();
                let _ = std::thread::Builder::new().spawn(move || answer(&door, pid, &listener));
            }
        })?;
        Ok(Inside {
            maps: Maps::new(),
            port,
            to,
        })
    }

    /// Between fork and exec: only plain system calls.
    pub fn enter(&self) -> io::Result<()> {
        self.maps.unshare()?;
        // SAFETY: the structure is zeroed as documented and lives through
        // the calls.
        unsafe {
            let s = check(libc::socket(
                libc::AF_INET,
                libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
                0,
            ))?;
            let mut a: libc::sockaddr_in = std::mem::zeroed();
            a.sin_family = libc::AF_INET as _;
            a.sin_port = self.port.to_be();
            a.sin_addr.s_addr = u32::from_ne_bytes([127, 0, 0, 1]);
            check(libc::bind(
                s,
                (&raw const a).cast(),
                size_of_val(&a) as libc::socklen_t,
            ))?;
            check(libc::listen(s, 128))?;

            let sent = send(&self.to, s);
            libc::close(s);
            sent
        }
    }
}

/// Sends this process's number and `fd` through `to`. Only plain system
/// calls: it runs between fork and exec.
pub(super) fn send(to: &UnixStream, fd: RawFd) -> io::Result<()> {
    // SAFETY: the structures are zeroed as documented and live through the
    // call; the control buffer has room for one descriptor.
    unsafe {
        let pid = libc::getpid().to_ne_bytes();
        let mut part = libc::iovec {
            iov_base: pid.as_ptr().cast_mut().cast(),
            iov_len: pid.len(),
        };
        let mut control = Control([0; 64]);
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = &raw mut part;
        m.msg_iovlen = 1;
        m.msg_control = control.0.as_mut_ptr().cast();
        m.msg_controllen = libc::CMSG_SPACE(4) as _;
        let c = libc::CMSG_FIRSTHDR(&raw const m);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(4) as _;
        libc::CMSG_DATA(c).cast::<RawFd>().write_unaligned(fd);
        if libc::sendmsg(to.as_raw_fd(), &raw const m, libc::MSG_NOSIGNAL) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The program's process, and the descriptor it sent.
pub(super) fn receive(from: &UnixStream) -> Option<(c_int, OwnedFd)> {
    let mut pid = [0u8; 4];
    // SAFETY: as in `send`; a descriptor that arrived is this process's own.
    unsafe {
        let mut part = libc::iovec {
            iov_base: pid.as_mut_ptr().cast(),
            iov_len: pid.len(),
        };
        let mut control = Control([0; 64]);
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = &raw mut part;
        m.msg_iovlen = 1;
        m.msg_control = control.0.as_mut_ptr().cast();
        m.msg_controllen = size_of::<Control>() as _;
        let n = loop {
            let n = libc::recvmsg(from.as_raw_fd(), &raw mut m, libc::MSG_CMSG_CLOEXEC);
            if n >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break n;
            }
        };
        let c = libc::CMSG_FIRSTHDR(&raw const m);
        if n != 4 || c.is_null() || (*c).cmsg_type != libc::SCM_RIGHTS {
            return None;
        }
        let fd = libc::CMSG_DATA(c).cast::<RawFd>().read_unaligned();
        Some((c_int::from_ne_bytes(pid), OwnedFd::from_raw_fd(fd)))
    }
}

/// Answers what arrives at the program's socket, as long as it runs.
fn answer(door: &Door, pid: c_int, listener: &OwnedFd) {
    // SAFETY: a new descriptor of this process's own, or an error.
    let process = unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as c_int;
        if fd < 0 {
            return;
        }
        OwnedFd::from_raw_fd(fd)
    };
    loop {
        let mut wait = [listener, &process].map(|fd| libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: the list is as long as said, and what is accepted is this
        // process's own.
        unsafe {
            if libc::poll(wait.as_mut_ptr(), 2, -1) < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            }
            if wait[0].revents & libc::POLLIN != 0 {
                let fd = libc::accept4(
                    listener.as_raw_fd(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    libc::SOCK_CLOEXEC,
                );
                if fd >= 0 {
                    door.serve_one(OwnedFd::from_raw_fd(fd).into());
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            } else if wait[1].revents != 0 {
                return;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e;
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const ARCH: u32 = 0;

/// Whether [`filter`] knows this kind of processor.
pub const FILTER_WORKS: bool = ARCH != 0;

/// What the filter has NotepadEX decide.
#[derive(Clone, Copy, PartialEq)]
pub enum Asked {
    Nothing,
    /// Every `connect` ([`super::connects`]).
    Connections,
}

const FASTOPEN: u32 = 0x2000_0000;

/// The filter for system calls: sockets of this computer, TCP, and what
/// tells a program its own addresses. Nothing that goes around Landlock, or
/// around the questions of [`Asked::Connections`].
pub fn filter(asked: Asked) -> Vec<sock_filter> {
    const LOAD: u16 = 0x20;
    const AND: u16 = 0x54;
    const IS: u16 = 0x15;
    const AT_LEAST: u16 = 0x35;
    const HAS: u16 = 0x45;
    const RETURN: u16 = 0x06;
    const ALLOW: u32 = 0x7fff_0000;
    const ERROR: u32 = 0x0005_0000;
    const ASK: u32 = 0x7fc0_0000;
    let op = |code, k| sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    };
    // the low half of an argument
    let arg = |n: u32| op(LOAD, 16 + 8 * n);
    let test = |code, k: u32, jt: usize, jf: usize| sock_filter {
        code,
        jt: jt as u8,
        jf: jf as u8,
        k,
    };
    let refuse = op(RETURN, ERROR | libc::EACCES as u32);
    let allow = op(RETURN, ALLOW);
    let call = op(LOAD, 0);
    let mut f = vec![
        // calls for another kind of processor have other numbers
        op(LOAD, 4),
        test(IS, ARCH, 1, 0),
        op(RETURN, ERROR | libc::EPERM as u32),
        call,
    ];
    if cfg!(target_arch = "x86_64") {
        f.push(test(AT_LEAST, 0x4000_0000, 0, 1));
        f.push(op(RETURN, ERROR | libc::EPERM as u32));
    }
    // it can make sockets without the calls below
    f.push(test(IS, libc::SYS_io_uring_setup as u32, 0, 1));
    f.push(op(RETURN, ERROR | libc::ENOSYS as u32));
    if asked == Asked::Connections {
        f.push(test(IS, libc::SYS_connect as u32, 0, 1));
        f.push(op(RETURN, ASK));
    }
    for (n, flags) in [
        (libc::SYS_sendto, 3),
        (libc::SYS_sendmsg, 2),
        (libc::SYS_sendmmsg, 3),
    ] {
        f.push(test(IS, n as u32, 0, 4));
        f.push(arg(flags));
        f.push(test(HAS, FASTOPEN, 0, 1));
        f.push(refuse);
        f.push(allow);
    }
    f.push(test(IS, libc::SYS_socket as u32, 1, 0));
    f.push(allow);
    f.extend([
        arg(0),
        test(IS, libc::AF_UNIX as u32, 0, 1),
        allow,
        test(IS, libc::AF_NETLINK as u32, 0, 4),
        arg(2),
        test(IS, libc::NETLINK_ROUTE as u32, 0, 1),
        allow,
        refuse,
        test(IS, libc::AF_INET as u32, 2, 0),
        test(IS, libc::AF_INET6 as u32, 1, 0),
        refuse,
        arg(1),
        // (without SOCK_NONBLOCK and SOCK_CLOEXEC)
        op(AND, 0xf),
        test(IS, libc::SOCK_STREAM as u32, 1, 0),
        refuse,
        arg(2),
        test(IS, 0, 1, 0),
        test(IS, libc::IPPROTO_TCP as u32, 0, 1),
        allow,
        refuse,
    ]);
    f
}

/// Closes sockets that are files, which Landlock does not. A pair of
/// sockets stays: that leads nowhere else.
pub fn no_socket_files() -> Vec<sock_filter> {
    let op = |code, jt, jf, k| sock_filter { code, jt, jf, k };
    let refuse = |e: c_int| op(0x06, 0, 0, 0x0005_0000 | e as u32);
    let allow = op(0x06, 0, 0, 0x7fff_0000);
    let mut f = vec![
        op(0x20, 0, 0, 4),
        op(0x15, 1, 0, ARCH),
        refuse(libc::EPERM),
        op(0x20, 0, 0, 0),
    ];
    if cfg!(target_arch = "x86_64") {
        f.extend([op(0x35, 0, 1, 0x4000_0000), refuse(libc::EPERM)]);
    }
    f.extend([
        op(0x15, 0, 1, libc::SYS_io_uring_setup as u32),
        refuse(libc::ENOSYS),
        op(0x15, 1, 0, libc::SYS_socket as u32),
        allow,
        // (the family)
        op(0x20, 0, 0, 16),
        op(0x15, 0, 1, libc::AF_UNIX as u32),
        refuse(libc::EACCES),
        // the computer around a virtual one, WSL's Windows too
        op(0x15, 0, 1, libc::AF_VSOCK as u32),
        refuse(libc::EACCES),
        allow,
    ]);
    f
}

/// Between fork and exec, after `PR_SET_NO_NEW_PRIVS`.
pub fn install(filter: &[sock_filter]) -> io::Result<()> {
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_ptr().cast_mut(),
    };
    // SAFETY: the kernel only reads the filter, which is as long as said.
    check(unsafe {
        libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            &raw const program,
        )
    })
    .map(|_| ())
}
