//! `file://` URIs, the way language servers name documents.

use std::path::{Path, PathBuf};

fn keep(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/' | b':')
}

/// `/home/me/a b.rs` -> `file:///home/me/a%20b.rs`;
/// `C:\src\x.c` -> `file:///C:/src/x.c`.
pub fn path_to_uri(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s);
    let mut out = String::from("file://");
    if !s.starts_with('/') {
        out.push('/');
    }
    for b in s.bytes() {
        if keep(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The reverse of [`path_to_uri`]; `None` for anything but a `file:` URI.
pub fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // an optional authority ("localhost") before the path
    let rest = &rest[rest.find('/')?..];
    let bytes = rest.as_bytes();
    let mut raw = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            raw.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            raw.push(bytes[i]);
            i += 1;
        }
    }
    let s = String::from_utf8(raw).ok()?;
    // "/C:/x" is a Windows drive path
    let b = s.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return Some(PathBuf::from(s[1..].replace('/', "\\")));
    }
    Some(PathBuf::from(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let p = Path::new("/home/me/a b/ü.rs");
        let u = path_to_uri(p);
        assert_eq!(u, "file:///home/me/a%20b/%C3%BC.rs");
        assert_eq!(path_from_uri(&u).unwrap(), p);
        assert_eq!(path_to_uri(Path::new(r"C:\src\x.c")), "file:///C:/src/x.c");
        assert_eq!(
            path_from_uri("file:///C:/src/x.c").unwrap(),
            PathBuf::from(r"C:\src\x.c")
        );
        assert_eq!(
            path_from_uri("file:///c%3A/src/x.c").unwrap(),
            PathBuf::from(r"c:\src\x.c")
        );
        assert!(path_from_uri("untitled:1").is_none());
    }
}
