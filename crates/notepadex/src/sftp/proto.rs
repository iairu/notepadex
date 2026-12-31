//! An SFTP client: version 3 of the protocol, the one every server speaks
//! (draft-ietf-secsh-filexfer-02, as OpenSSH implements it). It talks over
//! any pair of byte streams; NotepadEX runs it over the `sftp` subsystem of
//! the system's `ssh` (see `mod.rs`), and the tests over a local
//! `sftp-server`.
//!
//! Only what an editor needs: list a folder, stat, read and write a whole
//! file. Reads and writes keep several requests in flight, so a file of a
//! few megabytes does not wait a round trip for every 32 KB.

use std::collections::HashMap;
use std::io::{self, Read, Write};

const INIT: u8 = 1;
const VERSION: u8 = 2;
const OPEN: u8 = 3;
const CLOSE: u8 = 4;
const READ: u8 = 5;
const WRITE: u8 = 6;
const OPENDIR: u8 = 11;
const READDIR: u8 = 12;
const REALPATH: u8 = 16;
const STAT: u8 = 17;
const STATUS: u8 = 101;
const HANDLE: u8 = 102;
const DATA: u8 = 103;
const NAME: u8 = 104;
const ATTRS: u8 = 105;

const FXF_READ: u32 = 0x01;
const FXF_WRITE: u32 = 0x02;
const FXF_CREAT: u32 = 0x08;
const FXF_TRUNC: u32 = 0x10;

const ATTR_SIZE: u32 = 0x01;
const ATTR_UIDGID: u32 = 0x02;
const ATTR_PERMISSIONS: u32 = 0x04;
const ATTR_ACMODTIME: u32 = 0x08;
const ATTR_EXTENDED: u32 = 0x8000_0000;

const FX_OK: u32 = 0;
const FX_EOF: u32 = 1;
const FX_NO_SUCH_FILE: u32 = 2;
const FX_PERMISSION_DENIED: u32 = 3;

/// Bytes asked for or sent by one READ or WRITE; every server takes 32 KB.
const CHUNK: usize = 32 * 1024;
/// READ or WRITE requests in flight at once.
const IN_FLIGHT: usize = 64;
/// The largest packet accepted from a server.
const MAX_PACKET: usize = 1024 * 1024;

/// Takes the parts of a file: where each is, and its bytes.
pub type Sink<'a> = &'a mut dyn FnMut(u64, &[u8]) -> io::Result<()>;

#[cfg(test)]
pub fn too_large(limit: u64) -> io::Error {
    io::Error::other(format!(
        "the file is larger than {} MB",
        limit.div_ceil(1024 * 1024)
    ))
}

/// What a stat gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub size: Option<u64>,
    pub permissions: Option<u32>,
    /// Seconds since 1970.
    pub mtime: Option<u32>,
}

impl Attrs {
    pub fn is_dir(&self) -> bool {
        self.permissions.is_some_and(|p| p & 0o170000 == 0o040000)
    }

    pub fn is_symlink(&self) -> bool {
        self.permissions.is_some_and(|p| p & 0o170000 == 0o120000)
    }
}

/// One name of a folder listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub attrs: Attrs,
}

/// The client. `R` reads what the server sends, `W` writes to it.
pub struct Client<R: Read, W: Write> {
    r: R,
    w: W,
    next_id: u32,
    /// The server's protocol version.
    pub version: u32,
}

/// An error status of the server as an `io::Error`.
fn status_error(code: u32, message: &str) -> io::Error {
    let kind = match code {
        FX_NO_SUCH_FILE => io::ErrorKind::NotFound,
        FX_PERMISSION_DENIED => io::ErrorKind::PermissionDenied,
        FX_EOF => io::ErrorKind::UnexpectedEof,
        _ => io::ErrorKind::Other,
    };
    let text = if message.is_empty() {
        match code {
            FX_NO_SUCH_FILE => crate::native_lang::ui("No such file").into_owned(),
            FX_PERMISSION_DENIED => crate::native_lang::ui("Permission denied").into_owned(),
            _ => crate::said!("SFTP error {code}"),
        }
    } else {
        message.to_string()
    };
    io::Error::new(kind, text)
}

fn bad(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("bad SFTP reply: {what}"),
    )
}

/// Writes the fields of a packet.
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u64(mut self, v: u64) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(self, v: &[u8]) -> Self {
        let mut s = self.u32(v.len() as u32);
        s.0.extend_from_slice(v);
        s
    }
    fn str(self, v: &str) -> Self {
        self.bytes(v.as_bytes())
    }
}

/// Reads the fields of a packet.
struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn u8(&mut self) -> io::Result<u8> {
        let (&v, rest) = self.0.split_first().ok_or_else(|| bad("short"))?;
        self.0 = rest;
        Ok(v)
    }
    fn u32(&mut self) -> io::Result<u32> {
        if self.0.len() < 4 {
            return Err(bad("short"));
        }
        let (v, rest) = self.0.split_at(4);
        self.0 = rest;
        Ok(u32::from_be_bytes(v.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok((u64::from(self.u32()?) << 32) | u64::from(self.u32()?))
    }
    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.u32()? as usize;
        if self.0.len() < n {
            return Err(bad("short"));
        }
        let (v, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(v)
    }
    fn string(&mut self) -> io::Result<String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
    fn attrs(&mut self) -> io::Result<Attrs> {
        let flags = self.u32()?;
        let mut a = Attrs::default();
        if flags & ATTR_SIZE != 0 {
            a.size = Some(self.u64()?);
        }
        if flags & ATTR_UIDGID != 0 {
            self.u32()?;
            self.u32()?;
        }
        if flags & ATTR_PERMISSIONS != 0 {
            a.permissions = Some(self.u32()?);
        }
        if flags & ATTR_ACMODTIME != 0 {
            self.u32()?;
            a.mtime = Some(self.u32()?);
        }
        if flags & ATTR_EXTENDED != 0 {
            for _ in 0..self.u32()? {
                self.bytes()?;
                self.bytes()?;
            }
        }
        Ok(a)
    }
}

impl<R: Read, W: Write> Client<R, W> {
    /// Says hello (SSH_FXP_INIT) and waits for the server's version.
    pub fn new(r: R, w: W) -> io::Result<Self> {
        let mut c = Client {
            r,
            w,
            next_id: 1,
            version: 0,
        };
        c.send(&Out::default().u8(INIT).u32(3).0)?;
        let packet = c.receive()?;
        let mut p = In(&packet);
        if p.u8()? != VERSION {
            return Err(bad("no version"));
        }
        c.version = p.u32()?;
        Ok(c)
    }

    fn send(&mut self, body: &[u8]) -> io::Result<()> {
        self.w.write_all(&(body.len() as u32).to_be_bytes())?;
        self.w.write_all(body)?;
        self.w.flush()
    }

    fn receive(&mut self) -> io::Result<Vec<u8>> {
        let mut len = [0u8; 4];
        self.r.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len == 0 || len > MAX_PACKET {
            return Err(bad("packet length"));
        }
        let mut body = vec![0u8; len];
        self.r.read_exact(&mut body)?;
        Ok(body)
    }

    /// Sends a request of type `kind`; returns its id.
    fn request(&mut self, kind: u8, fields: Out) -> io::Result<u32> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let mut body = Out::default().u8(kind).u32(id).0;
        body.extend_from_slice(&fields.0);
        self.send(&body)?;
        Ok(id)
    }

    /// The next reply: its type, id and the rest.
    fn reply(&mut self) -> io::Result<(u8, u32, Vec<u8>)> {
        let packet = self.receive()?;
        let mut p = In(&packet);
        let kind = p.u8()?;
        let id = p.u32()?;
        let rest = p.0.to_vec();
        Ok((kind, id, rest))
    }

    /// The reply to request `id`, which is the only one in flight.
    fn reply_to(&mut self, id: u32) -> io::Result<(u8, Vec<u8>)> {
        loop {
            let (kind, got, rest) = self.reply()?;
            if got == id {
                return Ok((kind, rest));
            }
        }
    }

    fn expect_status(kind: u8, rest: &[u8]) -> io::Result<()> {
        if kind != STATUS {
            return Err(bad("expected a status"));
        }
        let mut p = In(rest);
        let code = p.u32()?;
        if code == FX_OK {
            Ok(())
        } else {
            Err(status_error(code, &p.string().unwrap_or_default()))
        }
    }

    fn expect_handle(kind: u8, rest: &[u8]) -> io::Result<Vec<u8>> {
        let mut p = In(rest);
        match kind {
            HANDLE => Ok(p.bytes()?.to_vec()),
            STATUS => {
                let code = p.u32()?;
                Err(status_error(code, &p.string().unwrap_or_default()))
            }
            _ => Err(bad("expected a handle")),
        }
    }

    /// The absolute, canonical form of `path` (`.` is the home folder).
    pub fn realpath(&mut self, path: &str) -> io::Result<String> {
        let id = self.request(REALPATH, Out::default().str(path))?;
        let (kind, rest) = self.reply_to(id)?;
        let mut p = In(&rest);
        match kind {
            NAME => {
                if p.u32()? == 0 {
                    return Err(bad("no name"));
                }
                p.string()
            }
            STATUS => {
                let code = p.u32()?;
                Err(status_error(code, &p.string().unwrap_or_default()))
            }
            _ => Err(bad("expected a name")),
        }
    }

    /// The attributes of `path`, following links.
    pub fn stat(&mut self, path: &str) -> io::Result<Attrs> {
        let id = self.request(STAT, Out::default().str(path))?;
        let (kind, rest) = self.reply_to(id)?;
        let mut p = In(&rest);
        match kind {
            ATTRS => p.attrs(),
            STATUS => {
                let code = p.u32()?;
                Err(status_error(code, &p.string().unwrap_or_default()))
            }
            _ => Err(bad("expected attributes")),
        }
    }

    fn close(&mut self, handle: &[u8]) -> io::Result<()> {
        let id = self.request(CLOSE, Out::default().bytes(handle))?;
        let (kind, rest) = self.reply_to(id)?;
        Self::expect_status(kind, &rest)
    }

    /// The names in folder `path`, without `.` and `..`, in the server's
    /// order. Links are stat'ed, so a link to a folder lists as a folder.
    pub fn read_dir(&mut self, path: &str) -> io::Result<Vec<Entry>> {
        let id = self.request(OPENDIR, Out::default().str(path))?;
        let (kind, rest) = self.reply_to(id)?;
        let handle = Self::expect_handle(kind, &rest)?;
        let mut out = Vec::new();
        let result = loop {
            let id = self.request(READDIR, Out::default().bytes(&handle))?;
            let (kind, rest) = self.reply_to(id)?;
            let mut p = In(&rest);
            match kind {
                NAME => {
                    for _ in 0..p.u32()? {
                        let name = p.string()?;
                        let _long = p.bytes()?;
                        let attrs = p.attrs()?;
                        if name != "." && name != ".." {
                            out.push(Entry { name, attrs });
                        }
                    }
                }
                STATUS => {
                    let code = p.u32()?;
                    if code == FX_EOF {
                        break Ok(());
                    }
                    break Err(status_error(code, &p.string().unwrap_or_default()));
                }
                _ => break Err(bad("expected names")),
            }
        };
        let closed = self.close(&handle);
        result?;
        closed?;
        for e in out.iter_mut().filter(|e| e.attrs.is_symlink()) {
            let target = join(path, &e.name);
            if let Ok(a) = self.stat(&target) {
                e.attrs = a;
            }
        }
        Ok(out)
    }

    /// The whole content of file `path`; fails past `limit` bytes.
    #[cfg(test)]
    pub fn read_file(&mut self, path: &str, limit: u64) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.download(path, &mut |offset, data| {
            let end = offset + data.len() as u64;
            if end > limit {
                return Err(too_large(limit));
            }
            let (offset, end) = (offset as usize, end as usize);
            if end > out.len() {
                out.resize(end, 0);
            }
            out[offset..end].copy_from_slice(data);
            Ok(())
        })?;
        Ok(out)
    }

    /// Reads file `path` and gives `sink` its parts as they come, with
    /// where each is: not always in order. An error of `sink` stops it.
    pub fn download(&mut self, path: &str, sink: Sink) -> io::Result<()> {
        let id = self.request(OPEN, Out::default().str(path).u32(FXF_READ).u32(0))?;
        let (kind, rest) = self.reply_to(id)?;
        let handle = Self::expect_handle(kind, &rest)?;
        let result = self.read_all(&handle, sink);
        let closed = self.close(&handle);
        result?;
        closed
    }

    fn read_all(&mut self, handle: &[u8], sink: Sink) -> io::Result<()> {
        // the parts asked for, by request id: where they are, and their size
        let mut pending: HashMap<u32, (u64, u32)> = HashMap::new();
        let mut next: u64 = 0;
        // what came, and where the last of it ends
        let (mut got, mut end) = (0u64, 0u64);
        let mut eof = false;
        let mut error = None;
        loop {
            while !eof && error.is_none() && pending.len() < IN_FLIGHT {
                let id = self.request(
                    READ,
                    Out::default().bytes(handle).u64(next).u32(CHUNK as u32),
                )?;
                pending.insert(id, (next, CHUNK as u32));
                next += CHUNK as u64;
            }
            if pending.is_empty() {
                break;
            }
            let (kind, id, rest) = self.reply()?;
            let Some((offset, size)) = pending.remove(&id) else {
                continue;
            };
            let mut p = In(&rest);
            match kind {
                DATA => {
                    let data = p.bytes()?;
                    if error.is_some() {
                        continue;
                    }
                    let n = data.len() as u32;
                    if let Err(e) = sink(offset, data) {
                        error = Some(e);
                        continue;
                    }
                    got += u64::from(n);
                    end = end.max(offset + u64::from(n));
                    if 0 < n && n < size {
                        // a short read: ask for the rest of this part
                        let (offset, size) = (offset + u64::from(n), size - n);
                        let fields = Out::default().bytes(handle).u64(offset).u32(size);
                        let id = self.request(READ, fields)?;
                        pending.insert(id, (offset, size));
                    }
                }
                STATUS => {
                    let code = p.u32()?;
                    if code == FX_EOF {
                        eof = true;
                    } else if error.is_none() {
                        error = Some(status_error(code, &p.string().unwrap_or_default()));
                    }
                }
                _ => return Err(bad("expected data")),
            }
        }
        match error {
            Some(e) => Err(e),
            None if got != end => Err(io::Error::other(
                "the file changed while it was being read: open it again",
            )),
            None => Ok(()),
        }
    }

    /// (Its test needs OpenSSH's sftp-server, which is not on Windows.)
    #[cfg(all(test, unix))]
    pub fn write_file(&mut self, path: &str, data: &[u8]) -> io::Result<()> {
        self.upload(path, &mut &*data, &mut |_| ())
    }

    /// Writes what `from` reads as the whole content of file `path`,
    /// creating it when it does not exist. An existing file keeps its owner
    /// and permissions. `sent` is told how much more the server has.
    pub fn upload(
        &mut self,
        path: &str,
        from: &mut dyn Read,
        sent: &mut dyn FnMut(u64),
    ) -> io::Result<()> {
        let flags = FXF_WRITE | FXF_CREAT | FXF_TRUNC;
        let id = self.request(OPEN, Out::default().str(path).u32(flags).u32(0))?;
        let (kind, rest) = self.reply_to(id)?;
        let handle = Self::expect_handle(kind, &rest)?;
        let result = self.write_all(&handle, from, sent);
        let closed = self.close(&handle);
        result?;
        closed
    }

    fn write_all(
        &mut self,
        handle: &[u8],
        from: &mut dyn Read,
        sent: &mut dyn FnMut(u64),
    ) -> io::Result<()> {
        // the sizes of the parts sent, by request id
        let mut pending: HashMap<u32, u64> = HashMap::new();
        let mut offset = 0u64;
        let mut buf = vec![0u8; CHUNK];
        let mut end = false;
        let mut error = None;
        loop {
            while pending.len() < IN_FLIGHT && error.is_none() && !end {
                let n = match from.read(&mut buf) {
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                };
                if n == 0 {
                    end = true;
                    break;
                }
                let fields = Out::default().bytes(handle).u64(offset).bytes(&buf[..n]);
                let id = self.request(WRITE, fields)?;
                pending.insert(id, n as u64);
                offset += n as u64;
            }
            if pending.is_empty() {
                break;
            }
            let (kind, id, rest) = self.reply()?;
            let Some(n) = pending.remove(&id) else {
                continue;
            };
            match Self::expect_status(kind, &rest) {
                Ok(()) => sent(n),
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
        }
        match error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// `dir` and `name` joined with `/`.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// The folder above `path` (`/` stays `/`).
pub fn parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(i) => trimmed[..i].to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(join("/home/me", "a.txt"), "/home/me/a.txt");
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(parent("/home/me/a.txt"), "/home/me");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(parent("/home/me/"), "/home");
    }

    #[test]
    fn attrs_round_trip() {
        let mut packet = Out::default()
            .u32(ATTR_SIZE | ATTR_PERMISSIONS | ATTR_ACMODTIME)
            .u64(1234)
            .u32(0o040755)
            .u32(1)
            .u32(1_700_000_000)
            .0;
        packet.push(9);
        let mut p = In(&packet);
        let a = p.attrs().unwrap();
        assert_eq!(a.size, Some(1234));
        assert!(a.is_dir());
        assert_eq!(a.mtime, Some(1_700_000_000));
        assert_eq!(p.u8().unwrap(), 9);
    }

    /// Against OpenSSH's sftp-server, when it is installed.
    #[cfg(unix)]
    #[test]
    fn against_sftp_server() {
        let server = ["/usr/lib/openssh/sftp-server", "/usr/libexec/sftp-server"]
            .into_iter()
            .find(|p| std::path::Path::new(p).exists());
        let Some(server) = server else {
            eprintln!("no sftp-server: skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("nex-sftp-proto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let mut child = std::process::Command::new(server)
            .current_dir(&dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let r = child.stdout.take().unwrap();
        let w = child.stdin.take().unwrap();
        let mut c = Client::new(r, w).unwrap();
        assert_eq!(c.version, 3);
        let home = c.realpath(".").unwrap();
        assert_eq!(std::path::Path::new(&home), dir.canonicalize().unwrap());
        // a file of several chunks, not a multiple of the chunk size
        let data: Vec<u8> = (0..300_001u32).map(|i| (i * 7 % 251) as u8).collect();
        let file = join(&home, "big.bin");
        c.write_file(&file, &data).unwrap();
        assert_eq!(std::fs::read(dir.join("big.bin")).unwrap(), data);
        assert_eq!(c.read_file(&file, 10 << 20).unwrap(), data);
        assert!(c.read_file(&file, 100_000).is_err());
        // a shorter write truncates
        c.write_file(&file, b"short").unwrap();
        assert_eq!(c.read_file(&file, 1 << 20).unwrap(), b"short");
        assert_eq!(c.stat(&file).unwrap().size, Some(5));
        // empty file
        c.write_file(&join(&home, "empty"), b"").unwrap();
        assert_eq!(c.read_file(&join(&home, "empty"), 1 << 20).unwrap(), b"");
        let mut names: Vec<_> = c
            .read_dir(&home)
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.attrs.is_dir()))
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                ("big.bin".to_string(), false),
                ("empty".to_string(), false),
                ("sub".to_string(), true)
            ]
        );
        let err = c.read_file(&join(&home, "missing"), 1 << 20).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        drop(c);
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
