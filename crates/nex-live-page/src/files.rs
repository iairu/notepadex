//! From the path of a request to a file of the folder, and what kind of
//! file it is.

use std::path::{Path, PathBuf};

/// Where the path of a request leads.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    File(PathBuf),
    /// A folder asked for without the slash at its end: links on its page
    /// would lead elsewhere.
    Folder,
    /// Nothing is there now; the path is where the file would be.
    Nothing(PathBuf),
    /// Never answered: outside the folder, or hidden.
    Refused,
}

/// Undoes %-encoding. None for what is not UTF-8.
pub fn decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let digit = |b: Option<u8>| (b? as char).to_digit(16);
            let (high, low) = (digit(bytes.next())?, digit(bytes.next())?);
            out.push((high * 16 + low) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// The names of a path below the folder, as the path of an address.
pub fn encode(rel: &str) -> String {
    let mut out = String::new();
    for b in rel.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Names that start with a dot are for programs (`.git`, `.env`), except
/// the one the web itself uses.
fn hidden(name: &str) -> bool {
    name.starts_with('.') && name != ".well-known"
}

/// `path` as seen from `root`, with `/` between the names. None when it is
/// elsewhere, or hidden. Both are canonical.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let mut names = Vec::new();
    for part in path.strip_prefix(root).ok()?.components() {
        let std::path::Component::Normal(name) = part else {
            return None;
        };
        let name = name.to_str()?;
        if hidden(name) {
            return None;
        }
        names.push(name);
    }
    Some(names.join("/"))
}

/// The file that `path` (of a request, without its query) means. `root` is
/// canonical.
pub fn find(root: &Path, path: &str) -> Found {
    let Some(path) = decode(path) else {
        return Found::Refused;
    };
    let mut at = root.to_path_buf();
    for name in path.split('/').filter(|n| !n.is_empty()) {
        // (`:` is a drive or another stream of a file on Windows)
        let strange = name.contains(['\\', '\0', ':']) || name.chars().all(|c| c == '.');
        if strange || hidden(name) {
            return Found::Refused;
        }
        at.push(name);
    }
    let Ok(real) = at.canonicalize() else {
        return Found::Nothing(at);
    };
    // a link may lead out of the folder, and Windows has other names for a
    // file (GIT~1)
    if relative(root, &real).is_none() {
        return Found::Refused;
    }
    if real.is_dir() {
        if !path.ends_with('/') {
            return Found::Folder;
        }
        for index in ["index.html", "index.htm"] {
            if let Found::File(file) = find(root, &format!("{}/{index}", encode(&path))) {
                return Found::File(file);
            }
        }
        return Found::Nothing(real.join("index.html"));
    }
    // (a pipe or a device would never end)
    if real.is_file() {
        Found::File(real)
    } else {
        Found::Refused
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Whether a file is a web page that can be previewed.
pub fn is_page(path: &Path) -> bool {
    matches!(extension(path).as_str(), "html" | "htm" | "xhtml" | "shtml")
}

/// The type of a file, and whether it is text.
pub fn kind(path: &Path) -> (&'static str, bool) {
    match extension(path).as_str() {
        // (as XML, a page that is being typed would be an error message)
        "html" | "htm" | "xhtml" | "shtml" => ("text/html", true),
        "css" => ("text/css", true),
        "js" | "mjs" | "cjs" => ("text/javascript", true),
        "json" | "map" => ("application/json", true),
        "webmanifest" => ("application/manifest+json", true),
        "svg" => ("image/svg+xml", true),
        "xml" => ("application/xml", true),
        "txt" | "md" | "glsl" | "vert" | "frag" | "wgsl" | "vtt" | "ts" | "tsx" | "jsx"
        | "scss" | "less" => ("text/plain", true),
        "csv" => ("text/csv", true),
        "wasm" => ("application/wasm", false),
        "png" => ("image/png", false),
        "jpg" | "jpeg" => ("image/jpeg", false),
        "gif" => ("image/gif", false),
        "webp" => ("image/webp", false),
        "avif" => ("image/avif", false),
        "bmp" => ("image/bmp", false),
        "ico" => ("image/x-icon", false),
        "woff" => ("font/woff", false),
        "woff2" => ("font/woff2", false),
        "ttf" => ("font/ttf", false),
        "otf" => ("font/otf", false),
        "mp3" => ("audio/mpeg", false),
        "wav" => ("audio/wav", false),
        "ogg" | "oga" | "opus" => ("audio/ogg", false),
        "m4a" => ("audio/mp4", false),
        "flac" => ("audio/flac", false),
        "mp4" | "m4v" => ("video/mp4", false),
        "webm" => ("video/webm", false),
        "ogv" => ("video/ogg", false),
        "mov" => ("video/quicktime", false),
        "pdf" => ("application/pdf", false),
        "zip" => ("application/zip", false),
        "glb" => ("model/gltf-binary", false),
        "gltf" => ("model/gltf+json", true),
        _ => ("application/octet-stream", false),
    }
}

/// Where the script that updates a page goes: as early as it can, because
/// after an unfinished comment, script or tag it would be lost.
pub fn script_place(html: &[u8]) -> usize {
    let b = html;
    let mut best = 0;
    let mut i = 0;
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let rest = &b[i..];
        if rest.starts_with(b"<!--") {
            match rest[4..].windows(3).position(|w| w == b"-->") {
                Some(end) => i += 4 + end + 3,
                None => return best,
            }
            continue;
        }
        let tag = |name: &str| {
            rest.len() > name.len()
                && rest[..name.len()].eq_ignore_ascii_case(name.as_bytes())
                && !rest[name.len()].is_ascii_alphanumeric()
                && rest[name.len()] != b'-'
        };
        let head = tag("<head");
        if !(head || tag("<!doctype") || tag("<html")) {
            return best;
        }
        // the end of the tag; `>` may be in quotes
        let mut quote = None;
        let mut end = None;
        for (n, c) in rest.iter().enumerate() {
            match (quote, c) {
                (Some(q), c) if q == *c => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(*c),
                (None, b'>') => {
                    end = Some(n + 1);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            return best;
        };
        i += end;
        best = i;
        if head {
            return best;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_comes_early() {
        for (html, before) in [
            ("<p>hi", ""),
            ("", ""),
            ("<!DOCTYPE html>\n<p>hi", "<!DOCTYPE html>"),
            (
                "<!doctype html><!-- <head> --><html lang='a>b'>\n<HEAD x>\n<title>",
                "<!doctype html><!-- <head> --><html lang='a>b'>\n<HEAD x>",
            ),
            ("<html><header>", "<html>"),
            ("<html><!-- open <head>", "<html>"),
            ("<html><head", "<html>"),
            ("é<head>", ""),
        ] {
            assert_eq!(&html[..script_place(html.as_bytes())], before, "{html}");
        }
    }

    #[test]
    fn names_go_through_addresses() {
        let name = "a b/ž#?%.html";
        assert_eq!(encode(name), "a%20b/%C5%BE%23%3F%25.html");
        assert_eq!(decode(&encode(name)).unwrap(), name);
        assert_eq!(decode("%zz"), None);
        assert_eq!(decode("%2"), None);
        assert_eq!(decode("%ff"), None);
    }
}
