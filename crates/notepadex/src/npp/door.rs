//! The way out of a plugin that is limited to some sites, in its process.
//!
//! NotepadEX is a proxy for it (crate nex-fence) and wants a password.
//! Plugins with libcurl find both in the variables. Those that use Windows'
//! own functions (WinINet) can be told of a proxy, not of its password: so
//! they are told of a small one here, which passes everything on with the
//! password.

use base64::Engine as _;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;

/// The most that comes before the content of a request.
const HEAD: usize = 64 * 1024;

/// The proxy of NotepadEX: its port and what a request has to say.
#[derive(Clone, Debug, PartialEq)]
pub struct Proxy {
    port: u16,
    line: String,
}

impl Proxy {
    /// From `http://name:password@127.0.0.1:port`.
    pub fn from_url(url: &str) -> Option<Proxy> {
        let (who, place) = url.strip_prefix("http://")?.rsplit_once('@')?;
        let port = place.trim_end_matches('/').strip_prefix("127.0.0.1:")?;
        let pass = base64::engine::general_purpose::STANDARD.encode(who);
        Some(Proxy {
            port: port.parse().ok()?,
            line: format!("Proxy-Authorization: Basic {pass}\r\n"),
        })
    }

    /// Passes a connection on, with the password in its first request.
    /// (NotepadEX ends a connection after the first, or passes on all that
    /// follows.)
    fn pass_on(&self, mut from: TcpStream) -> io::Result<()> {
        let mut head = Vec::new();
        let mut part = [0; 4096];
        let first = loop {
            let n = from.read(&mut part)?;
            head.extend_from_slice(&part[..n]);
            if n == 0 || head.len() > HEAD {
                return Ok(());
            }
            // the end of the first line, once all of the head is there
            if head.windows(4).any(|w| w == b"\r\n\r\n") {
                break head.iter().position(|b| *b == b'\n').unwrap_or(0) + 1;
            }
        };
        let mut to = TcpStream::connect(("127.0.0.1", self.port))?;
        to.write_all(&[&head[..first], self.line.as_bytes(), &head[first..]].concat())?;
        let (mut back_from, mut back_to) = (to.try_clone()?, from.try_clone()?);
        std::thread::spawn(move || {
            let _ = io::copy(&mut back_from, &mut back_to);
            let _ = back_to.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
        Ok(())
    }
}

/// Opens the small proxy; its port. `own` says whether a connection from
/// there is this process's: others have no business here.
pub fn open(proxy: Proxy, own: fn(SocketAddr, u16) -> bool) -> io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let proxy = Arc::new(proxy);
    std::thread::Builder::new().spawn(move || {
        for from in listener.incoming().flatten() {
            let proxy = proxy.clone();
            // (out of threads: this connection is dropped)
            let _ = std::thread::Builder::new().spawn(move || {
                if from.peer_addr().is_ok_and(|a| own(a, port)) {
                    let _ = proxy.pass_on(from);
                }
            });
        }
    })?;
    Ok(port)
}

/// Whether the connection from `from` to `port` here was made by this
/// process.
#[cfg(windows)]
pub fn is_own(from: SocketAddr, port: u16) -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
    };
    const AF_INET: u32 = 2;
    let mut size = 0u32;
    for _ in 0..5 {
        let mut table = vec![0u32; size as usize / 4 + 1];
        size = table.len() as u32 * 4;
        // SAFETY: the buffer is as large as the call is told, and aligned.
        // The table has as many rows as it says.
        unsafe {
            let e = GetExtendedTcpTable(
                table.as_mut_ptr().cast(),
                &raw mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            );
            // ERROR_INSUFFICIENT_BUFFER: it grew
            if e == 122 {
                size += 1024;
                continue;
            }
            if e != 0 {
                return false;
            }
            let t: *const MIB_TCPTABLE_OWNER_PID = table.as_ptr().cast();
            let rows = std::slice::from_raw_parts(
                (&raw const (*t).table).cast::<windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID>(),
                (*t).dwNumEntries as usize,
            );
            let of = |p: u32| u16::from_be(p as u16);
            return rows.iter().any(|r| {
                of(r.dwLocalPort) == from.port()
                    && of(r.dwRemotePort) == port
                    && r.dwOwningPid == std::process::id()
            });
        }
    }
    false
}

/// Has Windows' own functions in this process use the proxy at `port`:
/// WinINet, and urlmon with what is built on it.
#[cfg(windows)]
pub fn use_for_windows(port: u16) {
    use windows_sys::Win32::Networking::WinInet::{
        InternetSetOptionA, INTERNET_OPEN_TYPE_PROXY, INTERNET_OPTION_PROXY, INTERNET_PROXY_INFO,
    };
    use windows_sys::Win32::System::Com::Urlmon::UrlMkSetSessionOption;
    let proxy = format!("127.0.0.1:{port}\0");
    let info = INTERNET_PROXY_INFO {
        dwAccessType: INTERNET_OPEN_TYPE_PROXY,
        lpszProxy: proxy.as_ptr().cast_mut().cast(),
        lpszProxyBypass: std::ptr::null_mut(),
    };
    // SAFETY: the structure and its text live through the call. Without a
    // handle it counts for the process.
    unsafe {
        InternetSetOptionA(
            std::ptr::null(),
            INTERNET_OPTION_PROXY,
            (&raw const info).cast(),
            std::mem::size_of_val(&info) as u32,
        );
        UrlMkSetSessionOption(
            INTERNET_OPTION_PROXY,
            (&raw const info).cast(),
            std::mem::size_of_val(&info) as u32,
            0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxies_with_a_password() {
        let p = Proxy::from_url("http://nex:secret@127.0.0.1:81").unwrap();
        assert_eq!(p.port, 81);
        assert_eq!(p.line, "Proxy-Authorization: Basic bmV4OnNlY3JldA==\r\n");
        assert_eq!(Proxy::from_url("http://127.0.0.1:81"), None);
        assert_eq!(Proxy::from_url("http://a:b@example.com:81"), None);
    }

    #[test]
    fn requests_get_the_password() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                let mut all = Vec::new();
                s.read_to_end(&mut all).unwrap();
                s.write_all(&all).unwrap();
            }
        });
        let proxy = Proxy::from_url(&format!("http://a:b@127.0.0.1:{port}")).unwrap();
        let asked = |own: fn(SocketAddr, u16) -> bool| {
            let port = open(proxy.clone(), own).unwrap();
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET http://x/ HTTP/1.1\r\nHost: ").unwrap();
            s.write_all(b"x\r\n\r\nmore").unwrap();
            s.shutdown(Shutdown::Write).unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        };
        assert_eq!(
            asked(|_, _| true),
            "GET http://x/ HTTP/1.1\r\nProxy-Authorization: Basic YTpi\r\nHost: x\r\n\r\nmore"
        );
        assert_eq!(asked(|_, _| false), "");
    }
}
