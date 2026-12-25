//! `file://` URIs, the way language servers name documents.

use nex_core::wsl::Distro;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn keep(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/')
}

/// `/home/me/a b.rs` -> `file:///home/me/a%20b.rs`;
/// `C:\src\x.c` -> `file:///c%3A/src/x.c`, the way Visual Studio Code
/// writes it: some servers (Elm's, Prisma's) turn what they get into this
/// form and then do not find the document under the name it was sent with.
pub fn path_to_uri(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    // a UNC path (\\server\share, \\wsl.localhost\Ubuntu): the server is
    // the URI's authority, file://server/share/...
    let unc = s
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("//?/UNC/"))
        .map(|_| format!("/{}", &s[7..]));
    let s = match &unc {
        Some(u) => u.as_str(),
        None => s.strip_prefix("//?/").unwrap_or(&s),
    };
    let (mut out, s) = match s.strip_prefix("//") {
        Some(rest) => (String::from("file://"), rest),
        None if s.starts_with('/') => (String::from("file://"), s),
        None => (String::from("file:///"), s),
    };
    let drive = s.as_bytes().get(1) == Some(&b':');
    for (i, b) in s.bytes().enumerate() {
        if i == 0 && drive {
            out.push(b.to_ascii_lowercase() as char);
        } else if keep(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The reverse of [`path_to_uri`]; `None` for anything but a `file:` URI.
pub fn path_from_uri(uri: &str) -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    if let Some(path) = crate::web::path_of(uri) {
        return Some(path);
    }
    path_in_uri(uri)
}

/// The path that `uri` spells out. In the web app that is not the name of
/// the document, but different for every one.
pub fn path_in_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // an optional authority ("localhost") before the path; any other is
    // the server of a UNC path
    let slash = rest.find('/')?;
    let host = decode(&rest[..slash])?;
    let s = decode(&rest[slash..])?;
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return Some(PathBuf::from(format!(r"\\{host}{}", s.replace('/', "\\"))));
    }
    // "/C:/x" is a Windows drive path
    let b = s.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        let drive = s[1..2].to_ascii_uppercase();
        return Some(PathBuf::from(drive + &s[2..].replace('/', "\\")));
    }
    Some(PathBuf::from(s))
}

/// `%XX` escapes decoded.
fn decode(rest: &str) -> Option<String> {
    let bytes = rest.as_bytes();
    let mut raw = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 3 <= bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            raw.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            raw.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(raw).ok()
}

/// A language server running inside a WSL distro names the distro's files
/// `file:///home/...` and Windows drives `file:///mnt/c/...`; the editor
/// names them `file://wsl.localhost/<distro>/home/...` and `file:///C:/...`.
/// Every message to and from such a server goes through this map, URIs
/// and paths in keys (a workspace edit's `changes`) included.
#[derive(Debug, Clone)]
pub struct WslMap {
    distro: Distro,
}

impl WslMap {
    pub fn new(distro: Distro) -> WslMap {
        WslMap { distro }
    }

    /// Editor -> server.
    pub fn to_server(&self, v: &mut Value) {
        walk(v, &|s| self.str_to_server(s));
    }

    /// Server -> editor.
    pub fn to_client(&self, v: &mut Value) {
        walk(v, &|s| self.str_to_client(s));
    }

    fn str_to_server(&self, s: &str) -> Option<String> {
        if let Some(rest) = strip_prefix_ci(s, "file://") {
            // file://wsl.localhost/<distro>/x -> file:///x
            let slash = rest.find('/').unwrap_or(rest.len());
            let host = decode(&rest[..slash])?;
            let after = &rest[slash..];
            if host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$") {
                let after = after.strip_prefix('/')?;
                let end = after.find('/').unwrap_or(after.len());
                if !decode(&after[..end])?.eq_ignore_ascii_case(&self.distro.name) {
                    return None;
                }
                let tail = &after[end..];
                return Some(format!(
                    "file://{}",
                    if tail.is_empty() { "/" } else { tail }
                ));
            }
            // file:///C:/x -> file:///mnt/c/x
            if host.is_empty() {
                let b = after.as_bytes();
                let colon = if after.get(2..3) == Some(":") {
                    3
                } else if after
                    .get(2..5)
                    .is_some_and(|c| c.eq_ignore_ascii_case("%3A"))
                {
                    5
                } else {
                    return None;
                };
                if b.len() > 1 && b[0] == b'/' && b[1].is_ascii_alphabetic() {
                    let letter = (b[1] as char).to_ascii_lowercase();
                    return Some(format!("file:///mnt/{letter}{}", &after[colon..]));
                }
            }
            return None;
        }
        // a plain path of the distro's share (rootPath, ${rootPath} in
        // settings); drive paths are left alone, as text can look like them
        let (d, linux) = nex_core::wsl::split_str(s)?;
        d.name
            .eq_ignore_ascii_case(&self.distro.name)
            .then_some(linux)
    }

    fn str_to_client(&self, s: &str) -> Option<String> {
        let path = s.strip_prefix("file://")?;
        if !path.starts_with('/') {
            return None;
        }
        let rest = path.strip_prefix("/mnt/");
        if let Some(rest) = rest {
            let b = rest.as_bytes();
            if !b.is_empty() && b[0].is_ascii_alphabetic() && (b.len() == 1 || b[1] == b'/') {
                let tail = if b.len() == 1 { "/" } else { &rest[1..] };
                return Some(format!(
                    "file:///{}:{tail}",
                    (b[0] as char).to_ascii_uppercase()
                ));
            }
        }
        Some(format!("{}{path}", self.distro.uri_prefix()))
    }
}

/// A language server running on an SSH server (nex_core::ssh) names its
/// files `file:///srv/app/x.rs`; the editor names them by their stand-ins,
/// `file:///<cache>/sftp/<user@host>/srv/app/x.rs`. Every message to and
/// from such a server goes through this map.
#[derive(Debug, Clone)]
pub struct SshMap {
    server: nex_core::ssh::Server,
    /// The cache folder, as it is and canonical.
    roots: Vec<PathBuf>,
}

impl SshMap {
    pub fn new(server: nex_core::ssh::Server) -> SshMap {
        let root = nex_core::ssh::cache_root();
        let mut roots = vec![root.clone()];
        if let Ok(c) = nex_core::fs::canonicalize(&root) {
            if c != root {
                roots.push(c);
            }
        }
        SshMap { server, roots }
    }

    fn remote(&self, local: &Path) -> Option<String> {
        self.roots.iter().find_map(|r| {
            let (server, path) = nex_core::ssh::remote_of(r, local)?;
            (server == self.server).then_some(path)
        })
    }

    fn str_to_server(&self, s: &str) -> Option<String> {
        if strip_prefix_ci(s, "file:").is_some() {
            let remote = self.remote(&path_from_uri(s)?)?;
            return Some(path_to_uri(Path::new(&remote)).replace('\\', "/"));
        }
        // a plain path of a stand-in (rootPath, ${rootPath} in settings)
        let raw = self
            .roots
            .iter()
            .any(|r| s.starts_with(&*r.to_string_lossy()));
        if raw {
            return self.remote(Path::new(s));
        }
        None
    }

    fn str_to_client(&self, s: &str) -> Option<String> {
        let rest = s.strip_prefix("file://")?;
        let path = decode(rest.get(rest.find('/')?..)?)?;
        let local = nex_core::ssh::local_of(&self.server, &path);
        Some(path_to_uri(&local))
    }
}

/// How the paths of a server that runs elsewhere differ from the editor's.
#[derive(Debug, Clone)]
pub enum PathMap {
    Wsl(WslMap),
    Ssh(SshMap),
}

impl PathMap {
    /// Editor -> server.
    pub fn to_server(&self, v: &mut Value) {
        match self {
            PathMap::Wsl(m) => m.to_server(v),
            PathMap::Ssh(m) => walk(v, &|s| m.str_to_server(s)),
        }
    }

    /// Server -> editor.
    pub fn to_client(&self, v: &mut Value) {
        match self {
            PathMap::Wsl(m) => m.to_client(v),
            PathMap::Ssh(m) => walk(v, &|s| m.str_to_client(s)),
        }
    }
}

fn strip_prefix_ci<'a>(s: &'a str, p: &str) -> Option<&'a str> {
    s.get(..p.len())
        .filter(|h| h.eq_ignore_ascii_case(p))
        .map(|_| &s[p.len()..])
}

fn walk(v: &mut Value, f: &dyn Fn(&str) -> Option<String>) {
    match v {
        Value::String(s) => {
            if let Some(n) = f(s) {
                *s = n;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| walk(x, f)),
        Value::Object(o) => {
            let keys: Vec<String> = o.keys().filter(|k| f(k).is_some()).cloned().collect();
            for k in keys {
                if let Some(x) = o.remove(&k) {
                    o.insert(f(&k).unwrap_or(k), x);
                }
            }
            o.values_mut().for_each(|x| walk(x, f));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_map() {
        let server = nex_core::ssh::Server::parse("me@host:2222").unwrap();
        let map = PathMap::Ssh(SshMap::new(server.clone()));
        let local = nex_core::ssh::local_of(&server, "/srv/my app/main.rs");
        let editor_uri = path_to_uri(&local);
        let mut v = serde_json::json!({
            "textDocument": {"uri": editor_uri, "text": "file:///not/a/uri/in/text but kept"},
            "rootPath": nex_core::ssh::local_of(&server, "/srv/my app").to_string_lossy(),
            "other": "file:///home/me/local.rs",
        });
        map.to_server(&mut v);
        assert_eq!(v["textDocument"]["uri"], "file:///srv/my%20app/main.rs");
        assert_eq!(v["rootPath"], "/srv/my app");
        // a file that is not of this server is left alone
        assert_eq!(v["other"], "file:///home/me/local.rs");
        let mut back = serde_json::json!({"uri": "file:///srv/my%20app/main.rs"});
        map.to_client(&mut back);
        assert_eq!(back["uri"], editor_uri.as_str());
    }

    #[test]
    fn round_trip() {
        let p = Path::new("/home/me/a b/ü.rs");
        let u = path_to_uri(p);
        assert_eq!(u, "file:///home/me/a%20b/%C3%BC.rs");
        assert_eq!(path_from_uri(&u).unwrap(), p);
        assert_eq!(
            path_to_uri(Path::new(r"C:\src\x.c")),
            "file:///c%3A/src/x.c"
        );
        assert_eq!(
            path_from_uri("file:///C:/src/x.c").unwrap(),
            PathBuf::from(r"C:\src\x.c")
        );
        assert_eq!(
            path_from_uri("file:///c%3A/src/x.c").unwrap(),
            PathBuf::from(r"C:\src\x.c")
        );
        assert!(path_from_uri("untitled:1").is_none());
        // UNC paths (a WSL distro's files)
        let wsl = Path::new(r"\\wsl.localhost\Ubuntu\home\me\a.rs");
        assert_eq!(path_to_uri(wsl), "file://wsl.localhost/Ubuntu/home/me/a.rs");
        assert_eq!(
            path_to_uri(Path::new(r"\\?\UNC\wsl.localhost\Ubuntu\x")),
            "file://wsl.localhost/Ubuntu/x"
        );
        assert_eq!(path_to_uri(Path::new(r"\\?\C:\x")), "file:///c%3A/x");
        assert_eq!(
            path_from_uri("file://wsl.localhost/Ubuntu/home/me/a.rs").unwrap(),
            wsl
        );
        assert_eq!(
            path_from_uri("file://wsl%24/Ubuntu/x").unwrap(),
            PathBuf::from(r"\\wsl$\Ubuntu\x")
        );
        assert_eq!(
            path_from_uri("file://localhost/home/x").unwrap(),
            PathBuf::from("/home/x")
        );
    }

    #[test]
    fn wsl_map() {
        use serde_json::json;
        let map = WslMap::new(Distro::new("Ubuntu"));
        let mut v = json!({
            "textDocument": {"uri": "file://wsl.localhost/Ubuntu/home/me/a.rs"},
            "rootPath": r"\\wsl.localhost\Ubuntu\home\me",
            "other": "file://wsl%24/ubuntu/x",
            "win": "file:///C:/src/x.c",
            "elsewhere": "file://wsl.localhost/Debian/x",
            "text": "/plain/text",
        });
        map.to_server(&mut v);
        assert_eq!(v["textDocument"]["uri"], "file:///home/me/a.rs");
        assert_eq!(v["rootPath"], "/home/me");
        assert_eq!(v["other"], "file:///x");
        assert_eq!(v["win"], "file:///mnt/c/src/x.c");
        assert_eq!(v["elsewhere"], "file://wsl.localhost/Debian/x");
        assert_eq!(v["text"], "/plain/text");
        let mut v = json!({"changes": {"file:///home/me/a.rs": [{"newText": "x"}]},
            "uri": "file:///mnt/c/src/x.c", "msg": "hello"});
        map.to_client(&mut v);
        assert_eq!(
            v["changes"]["file://wsl.localhost/Ubuntu/home/me/a.rs"][0]["newText"],
            "x"
        );
        assert_eq!(v["uri"], "file:///C:/src/x.c");
        assert_eq!(v["msg"], "hello");
        assert_eq!(
            path_from_uri("file://wsl.localhost/Ubuntu/home/me/a.rs").unwrap(),
            PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\a.rs")
        );
    }
}
