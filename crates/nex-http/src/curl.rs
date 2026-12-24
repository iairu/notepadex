//! cURL commands: read into a request, and written from one.

use crate::parse::{Body, BodyPart, Version};
use crate::prepare::{Kind, Prepared};

/// What a cURL command sends.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Curl {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
    pub timeout: Option<f32>,
    pub version: Version,
    /// Options that change what is sent and are not known here.
    pub ignored: Vec<String>,
}

/// Splits a command as bash does; the `^` of the Windows command prompt
/// and the `` ` `` of PowerShell at the end of a line join lines too.
fn words(s: &str) -> Result<Vec<String>, String> {
    // "Copy as cURL (cmd)" of the browsers escapes everything with ^
    let cmd = s.contains("^\"") || s.contains("^\n") || s.contains("^\r\n");
    let text = if cmd { unescape_cmd(s) } else { s.to_string() };
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if !cmd => match it.next() {
                Some('\r') => {
                    it.next_if_eq(&'\n');
                }
                Some('\n') => {}
                Some(c) => word.get_or_insert_default().push(c),
                None => {}
            },
            '`' if matches!(it.peek(), Some('\n' | '\r')) => {}
            '\'' if !cmd => {
                let w = word.get_or_insert_default();
                loop {
                    match it.next() {
                        Some('\'') => break,
                        Some(c) => w.push(c),
                        None => return Err("The cURL command has a ' without its pair.".into()),
                    }
                }
            }
            '$' if !cmd && it.peek() == Some(&'\'') => {
                it.next();
                ansi_c(&mut it, word.get_or_insert_default())?;
            }
            '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match it.next() {
                        Some('"') => break,
                        Some('\\') => match it.next() {
                            Some('\n') => {}
                            Some(c @ ('"' | '\\')) => w.push(c),
                            Some(c @ ('$' | '`')) if !cmd => w.push(c),
                            Some(c) => {
                                w.push('\\');
                                w.push(c);
                            }
                            None => {}
                        },
                        Some(c) => w.push(c),
                        None => return Err("The cURL command has a \" without its pair.".into()),
                    }
                }
            }
            c if c.is_whitespace() => out.extend(word.take()),
            // the end of the command
            ';' | '|' | '&' if !cmd && word.is_none() => break,
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    Ok(out)
}

fn unescape_cmd(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '^' {
            out.push(c);
            continue;
        }
        match it.next() {
            // a line break in the text is ^ and two line ends
            Some('\n') => {
                let mut after = it.clone();
                if after.next() == Some('\n') {
                    out.push('\n');
                    it = after;
                }
            }
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

/// The escapes of bash's `$'…'`.
fn ansi_c(it: &mut std::iter::Peekable<std::str::Chars>, out: &mut String) -> Result<(), String> {
    loop {
        let c = match it.next() {
            None => return Err("The cURL command has a ' without its pair.".into()),
            Some('\'') => return Ok(()),
            Some('\\') => it.next().unwrap_or('\\'),
            Some(c) => {
                out.push(c);
                continue;
            }
        };
        let digits = match c {
            'n' => '\n'.into(),
            'r' => '\r'.into(),
            't' => '\t'.into(),
            'x' => 2.into(),
            'u' => 4.into(),
            'U' => 8.into(),
            c => c.into(),
        };
        match digits {
            Escape::Char(c) => out.push(c),
            Escape::Hex(max) => {
                let hex = |it: &mut std::iter::Peekable<std::str::Chars>, max: usize| {
                    let mut n = 0u32;
                    for _ in 0..max {
                        let Some(d) = it.peek().and_then(|c| c.to_digit(16)) else {
                            break;
                        };
                        n = n * 16 + d;
                        it.next();
                    }
                    n
                };
                let mut n = hex(it, max);
                // a pair of surrogates, as Chrome writes emoji
                if (0xD800..0xDC00).contains(&n) {
                    let mut after = it.clone();
                    if after.next() == Some('\\') && after.next() == Some('u') {
                        let low = hex(&mut after, 4);
                        if (0xDC00..0xE000).contains(&low) {
                            n = 0x10000 + ((n - 0xD800) << 10) + (low - 0xDC00);
                            *it = after;
                        }
                    }
                }
                out.push(char::from_u32(n).unwrap_or('\u{FFFD}'));
            }
        }
    }
}

enum Escape {
    Char(char),
    Hex(usize),
}
impl From<char> for Escape {
    fn from(c: char) -> Escape {
        Escape::Char(c)
    }
}
impl From<usize> for Escape {
    fn from(n: usize) -> Escape {
        Escape::Hex(n)
    }
}

/// Whether a text is a cURL command.
pub fn is_curl(text: &str) -> bool {
    let t = text.trim_start();
    let t = t.strip_prefix("$ ").unwrap_or(t);
    ["curl ", "curl.exe ", "curl\\\n", "curl\t"]
        .iter()
        .any(|p| t.starts_with(p))
}

/// Short options that take a value, besides the ones read below.
const WITH_VALUE: &str = "oDcEKPQrtUwxyYzCh";
/// Long options that take a value and do not change what is sent.
const LONG_WITH_VALUE: &[&str] = &[
    "output",
    "dump-header",
    "cookie-jar",
    "cert",
    "key",
    "cacert",
    "capath",
    "config",
    "write-out",
    "proxy",
    "proxy-user",
    "resolve",
    "connect-to",
    "connect-timeout",
    "retry",
    "retry-delay",
    "retry-max-time",
    "max-redirs",
    "limit-rate",
    "interface",
    "ciphers",
    "tls-max",
    "output-dir",
    "stderr",
    "trace",
    "trace-ascii",
    "range",
    "aws-sigv4",
    "unix-socket",
    "noproxy",
    "speed-limit",
    "speed-time",
    "cert-type",
    "key-type",
    "pass",
    "oauth2-bearer",
];

fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Reads a cURL command.
pub fn from_curl(command: &str) -> Result<Curl, String> {
    let text = command.trim();
    let words = words(text.strip_prefix("$ ").unwrap_or(text))?;
    let mut it = words.into_iter();
    match it.next() {
        Some(w) if w == "curl" || w == "curl.exe" => {}
        _ => return Err("This is not a cURL command.".into()),
    }
    let mut c = Curl::default();
    let mut data: Vec<BodyPart> = Vec::new();
    let mut form: Vec<(String, bool)> = Vec::new();
    let (mut get, mut head, mut json, mut upload) = (false, false, false, false);
    while let Some(word) = it.next() {
        // each option of the word: "-sSXPOST" is -s, -S and -X POST
        let mut options: Vec<(String, Option<String>)> = Vec::new();
        if let Some(long) = word.strip_prefix("--") {
            options.push((long.to_string(), None));
        } else if let Some(short) = word.strip_prefix('-').filter(|s| !s.is_empty()) {
            for (i, o) in short.char_indices() {
                if "XHdFuAebmT".contains(o) || WITH_VALUE.contains(o) {
                    let rest = &short[i + o.len_utf8()..];
                    options.push((o.to_string(), (!rest.is_empty()).then(|| rest.to_string())));
                    break;
                }
                options.push((o.to_string(), None));
            }
        } else {
            if c.url.is_empty() {
                c.url = word;
            }
            continue;
        }
        for (name, attached) in options {
            let mut value = || {
                attached
                    .clone()
                    .or_else(|| it.next())
                    .ok_or_else(|| format!("The cURL option {word} has no value."))
            };
            match name.as_str() {
                "X" | "request" => c.method = value()?,
                "url" => c.url = value()?,
                "H" | "header" => {
                    let h = value()?;
                    // "Name;" is a header without a value
                    let (n, v) = h
                        .split_once(':')
                        .or_else(|| h.strip_suffix(';').map(|n| (n, "")))
                        .unwrap_or((&h, ""));
                    // "Name:" takes one of cURL's own away
                    if h.contains(':') && v.trim().is_empty() {
                        continue;
                    }
                    c.headers.push((n.trim().to_string(), v.trim().to_string()));
                }
                "d" | "data" | "data-ascii" | "data-binary" | "data-raw" | "json" => {
                    let v = value()?;
                    json |= name == "json";
                    if !data.is_empty() && name != "json" {
                        data.push(BodyPart::Text("&".into()));
                    }
                    data.push(match v.strip_prefix('@') {
                        Some(path) if name != "data-raw" => BodyPart::File {
                            path: path.to_string(),
                            variables: false,
                        },
                        _ => BodyPart::Text(v),
                    });
                }
                "data-urlencode" => {
                    let v = value()?;
                    if !data.is_empty() {
                        data.push(BodyPart::Text("&".into()));
                    }
                    data.push(BodyPart::Text(match v.split_once('=') {
                        Some(("", v)) => percent(v),
                        Some((n, v)) => format!("{n}={}", percent(v)),
                        None if v.contains('@') => {
                            c.ignored.push(format!("--data-urlencode {v}"));
                            String::new()
                        }
                        None => percent(&v),
                    }));
                }
                "F" | "form" => form.push((value()?, true)),
                "form-string" => form.push((value()?, false)),
                "u" | "user" => {
                    let v = value()?;
                    c.headers
                        .push(("Authorization".into(), format!("Basic {v}")));
                }
                "oauth2-bearer" => {
                    let v = value()?;
                    c.headers
                        .push(("Authorization".into(), format!("Bearer {v}")));
                }
                "A" | "user-agent" => {
                    let v = value()?;
                    c.headers.push(("User-Agent".into(), v));
                }
                "e" | "referer" => {
                    let v = value()?;
                    c.headers.push(("Referer".into(), v));
                }
                "b" | "cookie" => {
                    let v = value()?;
                    if v.contains('=') {
                        c.headers.push(("Cookie".into(), v));
                    } else {
                        c.ignored.push(format!("-b {v}"));
                    }
                }
                "m" | "max-time" => c.timeout = value()?.parse().ok(),
                "T" | "upload-file" => {
                    upload = true;
                    data.push(BodyPart::File {
                        path: value()?,
                        variables: false,
                    });
                }
                "I" | "head" => head = true,
                "G" | "get" => get = true,
                "http2" | "http2-prior-knowledge" => c.version = Version::Http2,
                "http1.1" | "http1.0" | "0" => c.version = Version::Http1,
                "k" | "insecure" => c.ignored.push("--insecure".into()),
                n if LONG_WITH_VALUE.contains(&n)
                    || n.chars().count() == 1 && WITH_VALUE.contains(n) =>
                {
                    let v = value()?;
                    if matches!(
                        n,
                        "x" | "proxy" | "E" | "cert" | "K" | "config" | "aws-sigv4" | "unix-socket"
                    ) {
                        c.ignored.push(format!("{word} {v}"));
                    }
                }
                _ => {}
            }
        }
    }
    if c.url.is_empty() {
        return Err("The cURL command has no address.".into());
    }
    let has = |c: &Curl, n: &str| crate::header(&c.headers, n).is_some();
    if get && !data.is_empty() {
        let mut query = String::new();
        for p in std::mem::take(&mut data) {
            match p {
                BodyPart::Text(t) => query.push_str(&t),
                BodyPart::File { path, .. } => c.ignored.push(format!("@{path}")),
            }
        }
        c.url.push(if c.url.contains('?') { '&' } else { '?' });
        c.url.push_str(&query);
    }
    let sends = !data.is_empty() || !form.is_empty();
    if c.method.is_empty() {
        c.method = match () {
            _ if head => "HEAD",
            _ if upload => "PUT",
            _ if sends => "POST",
            _ => "GET",
        }
        .into();
    }
    if !form.is_empty() {
        c.headers
            .retain(|(n, _)| !n.eq_ignore_ascii_case("content-type"));
        c.headers.push((
            "Content-Type".into(),
            format!("multipart/form-data; boundary={BOUNDARY}"),
        ));
        c.body = multipart(&form);
        return Ok(c);
    }
    if !data.is_empty() && !upload {
        if json {
            for n in ["Content-Type", "Accept"] {
                if !has(&c, n) {
                    c.headers.push((n.into(), "application/json".into()));
                }
            }
        } else if !has(&c, "content-type") {
            c.headers.push((
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ));
        }
    }
    for p in data {
        match (c.body.last_mut(), p) {
            (Some(BodyPart::Text(a)), BodyPart::Text(b)) => a.push_str(&b),
            (_, p) => c.body.push(p),
        }
    }
    Ok(c)
}

const BOUNDARY: &str = "----NotepadEXFormBoundary7MA4YWxk";

fn multipart(form: &[(String, bool)]) -> Body {
    let mut body = Vec::new();
    let mut text = String::new();
    for (field, files) in form {
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        text.push_str(&format!(
            "--{BOUNDARY}\nContent-Disposition: form-data; name=\"{name}\""
        ));
        let file = value.strip_prefix(['@', '<']).filter(|_| *files);
        let Some(spec) = file else {
            text.push_str(&format!("\n\n{value}\n"));
            continue;
        };
        let mut parts = spec.split(';');
        let path = parts.next().unwrap_or("").trim_matches('"').to_string();
        let mut filename = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();
        let mut kind = None;
        for p in parts {
            match p.trim().split_once('=') {
                Some(("type", t)) => kind = Some(t.to_string()),
                Some(("filename", f)) => filename = f.trim_matches('"').to_string(),
                _ => {}
            }
        }
        if value.starts_with('@') {
            text.push_str(&format!("; filename=\"{filename}\""));
            kind = kind.or(Some("application/octet-stream".into()));
        }
        if let Some(k) = kind {
            text.push_str(&format!("\nContent-Type: {k}"));
        }
        text.push_str("\n\n");
        body.push(BodyPart::Text(std::mem::take(&mut text)));
        body.push(BodyPart::File {
            path,
            variables: false,
        });
        text.push('\n');
    }
    text.push_str(&format!("--{BOUNDARY}--"));
    body.push(BodyPart::Text(text));
    body
}

impl Curl {
    /// The request as it stands in a `.http` file.
    pub fn to_http(&self) -> String {
        let mut out = String::new();
        if let Some(t) = self.timeout {
            out.push_str(&format!("# @timeout {t}\n"));
        }
        for i in &self.ignored {
            // on one line, whatever the command held
            let i: String = i.split_whitespace().collect::<Vec<_>>().join(" ");
            out.push_str(&format!("# left out of the cURL command: {i}\n"));
        }
        let one_line = |s: &str| s.replace(['\r', '\n'], " ");
        out.push_str(&format!(
            "{} {}{}\n",
            self.method,
            self.url.replace(' ', "%20").replace(['\r', '\n'], ""),
            match self.version {
                Version::Any => "",
                Version::Http1 => " HTTP/1.1",
                Version::Http2 => " HTTP/2",
            }
        ));
        for (n, v) in &self.headers {
            out.push_str(&format!("{}: {}\n", one_line(n), one_line(v)));
        }
        if self.body.is_empty() {
            return out;
        }
        out.push('\n');
        for p in &self.body {
            match p {
                BodyPart::Text(t) => out.push_str(t),
                BodyPart::File { path, .. } => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push_str(&format!("< {path}"));
                }
            }
        }
        out.push('\n');
        out
    }
}

/// A word quoted for bash (and zsh, Git Bash, WSL).
fn quote(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c);
    if !s.is_empty() && s.chars().all(plain) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The cURL command that sends the same.
pub fn to_curl(p: &Prepared) -> Result<String, String> {
    match p.kind {
        Kind::Http => {}
        Kind::WebSocket => return Err("cURL has no command for a WebSocket request.".into()),
        Kind::Grpc(_) => return Err("cURL has no command for a gRPC request.".into()),
    }
    let mut lines = Vec::new();
    let mut first = "curl".to_string();
    let usual = if p.body.is_empty() { "GET" } else { "POST" };
    if p.method == "HEAD" {
        first.push_str(" --head");
    } else if p.method != usual {
        first.push_str(&format!(" -X {}", quote(&p.method)));
    }
    if !p.no_redirect {
        first.push_str(" -L");
    }
    match p.version {
        Version::Any => {}
        Version::Http1 => first.push_str(" --http1.1"),
        Version::Http2 if p.url.starts_with("http:") => first.push_str(" --http2-prior-knowledge"),
        Version::Http2 => first.push_str(" --http2"),
    }
    lines.push(format!("{first} {}", quote(&p.url)));
    if let Some(t) = p.timeout {
        lines.push(format!("--max-time {t}"));
    }
    for (n, v) in &p.headers {
        let h = if v.is_empty() {
            format!("{n};")
        } else {
            format!("{n}: {v}")
        };
        lines.push(format!("-H {}", quote(&h)));
    }
    if !p.body.is_empty() {
        if crate::header(&p.headers, "content-type").is_none() {
            // cURL would call it a form
            lines.push("-H 'Content-Type:'".into());
        }
        let body = std::str::from_utf8(&p.body)
            .ok()
            .filter(|b| !b.contains('\0'))
            .ok_or("The body is not text, so it cannot be written into a cURL command.")?;
        lines.push(format!("--data-raw {}", quote(body)));
    }
    Ok(lines.join(" \\\n  "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn reads_what_browsers_copy() {
        let c = from_curl(
            "curl 'https://a.test/x?y=1' \\\n  -H 'Accept: */*' \\\r\n  -H 'X: it'\\''s' \\\n  --data-raw $'{\"a\":\"\\u0021\\ud83d\\ude00\\n\"}' --compressed",
        )
        .unwrap();
        assert_eq!(
            (c.method.as_str(), c.url.as_str()),
            ("POST", "https://a.test/x?y=1")
        );
        assert_eq!(c.headers[1].1, "it's");
        assert_eq!(c.body, [BodyPart::Text("{\"a\":\"!😀\n\"}".into())]);
        // Copy as cURL (cmd)
        let c = from_curl(
            "curl ^\"https://a.test/?a=1^&b=2^\" ^\r\n  -H ^\"A: ^\\^\"q^\\^\"^\" ^\r\n  --data-raw ^\"^{^\\^\"k^\\^\":1^}^\"",
        )
        .unwrap();
        assert_eq!(c.url, "https://a.test/?a=1&b=2");
        assert_eq!(c.headers[0].1, "\"q\"");
        assert_eq!(c.body, [BodyPart::Text("{\"k\":1}".into())]);
    }

    #[test]
    fn options() {
        let c =
            from_curl("$ curl -sSLXPUT -u me:pw -o out.txt http://a.test -d a=1 -d @f.txt | jq")
                .unwrap();
        assert_eq!(c.method, "PUT");
        assert_eq!(
            c.headers,
            h(&[
                ("Authorization", "Basic me:pw"),
                ("Content-Type", "application/x-www-form-urlencoded")
            ])
        );
        assert_eq!(c.body.len(), 2);
        let c = from_curl("curl -G a.test/x --data-urlencode 'q=a b' -d z=1").unwrap();
        assert_eq!(
            (c.method.as_str(), c.url.as_str()),
            ("GET", "a.test/x?q=a%20b&z=1")
        );
        let c = from_curl("curl --json '{}' a.test -k -m 5").unwrap();
        assert_eq!(c.headers.len(), 2);
        assert!(c.to_http().starts_with(
            "# @timeout 5\n# left out of the cURL command: --insecure\nPOST a.test\n"
        ));
        assert_eq!(from_curl("curl -I a.test").unwrap().method, "HEAD");
        assert!(from_curl("curl -X").is_err());
        assert!(from_curl("curl 'a").is_err());
        assert!(from_curl("curl -s").is_err());
        assert!(from_curl("wget a").is_err());
        assert!(is_curl("  $ curl x") && !is_curl("curly x"));
    }

    #[test]
    fn a_form_goes_through_a_file_and_back() {
        let c = from_curl("curl a.test -F 'n=v' -F 'f=@dir/p.png;type=image/png'").unwrap();
        let f = crate::parse(&c.to_http());
        let r = &f.requests[0];
        assert!(r.errors.is_empty());
        assert_eq!(r.body, c.body);
        assert_eq!(r.method, "POST");
    }

    #[test]
    fn writes_a_command_that_reads_the_same() {
        let p = Prepared {
            method: "PATCH".into(),
            url: "https://a.test/?a=1&b=2".into(),
            headers: h(&[("Content-Type", "application/json"), ("E", "")]),
            body: b"{\"it's\": 1}".to_vec(),
            timeout: Some(3.0),
            ..Default::default()
        };
        let text = to_curl(&p).unwrap();
        assert_eq!(
            text,
            "curl -X PATCH -L 'https://a.test/?a=1&b=2' \\\n  --max-time 3 \\\n  -H 'Content-Type: application/json' \\\n  -H 'E;' \\\n  --data-raw '{\"it'\\''s\": 1}'"
        );
        let c = from_curl(&text).unwrap();
        assert_eq!(
            (&c.method, &c.url, &c.headers),
            (&p.method, &p.url, &p.headers)
        );
        assert_eq!(c.body, [BodyPart::Text("{\"it's\": 1}".into())]);
        assert_eq!(c.timeout, Some(3.0));
        let binary = Prepared {
            body: vec![0xff],
            ..p
        };
        assert!(to_curl(&binary).is_err());
    }
}
