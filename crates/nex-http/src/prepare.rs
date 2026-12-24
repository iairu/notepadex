//! A request with its variables filled in, ready to be sent.

use crate::parse::{BodyPart, Request, Version};
use crate::vars::{authorization, Scope};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prepared {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub no_redirect: bool,
    pub no_cookies: bool,
    /// Seconds.
    pub timeout: Option<f32>,
    pub version: Version,
    pub kind: Kind,
    /// What a WebSocket or gRPC request sends, in order; the body has the
    /// same as it is shown.
    pub steps: Vec<Step>,
    /// A WebSocket is closed after them (Send All); it stays open for more
    /// otherwise.
    pub hang_up: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Kind {
    #[default]
    Http,
    WebSocket,
    Grpc(Grpc),
}

/// Which method of which service a gRPC request calls.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grpc {
    /// `package.Service`
    pub service: String,
    pub method: String,
    /// The `.proto` files as a `FileDescriptorSet`; without them the
    /// server is asked (server reflection).
    pub descriptors: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Send(Vec<u8>),
    /// `=== wait-for-server`: until the server has said something.
    Wait,
}

/// Fills in `r`'s variables and reads the files its body names.
pub fn prepare(r: &Request, scope: &Scope) -> Result<Prepared, String> {
    if let Some((line, e)) = r.errors.first() {
        return Err(format!("Line {}: {e}", line + 1));
    }
    let mut headers = Vec::new();
    for (name, value) in &r.headers {
        let mut value = scope.resolve(value)?;
        if value.contains(['\r', '\n', '\0']) {
            return Err(format!("The value of the header {name} has a line break."));
        }
        if name.eq_ignore_ascii_case("authorization") {
            value = authorization(&value);
        }
        // these follow from the body
        if name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            continue;
        }
        headers.push((name.clone(), value));
    }
    let url = scope.resolve(&r.url)?;
    let scheme = url
        .trim()
        .split_once("://")
        .map(|(s, _)| s.to_ascii_lowercase());
    let scheme = scheme.as_deref().unwrap_or("");
    let grpc = r.method == "GRPC" || matches!(scheme, "grpc" | "grpcs");
    let socket = r.method == "WEBSOCKET" || matches!(scheme, "ws" | "wss");
    let mut url = address(&url, crate::header(&headers, "host"))?;
    if grpc || socket {
        let steps = steps(r, scope)?;
        let kind = if grpc {
            url = with_scheme(&url, "http", "https");
            Kind::Grpc(service(r, &url, scope)?)
        } else {
            url = with_scheme(&url, "ws", "wss");
            Kind::WebSocket
        };
        return Ok(Prepared {
            method: if grpc { "GRPC" } else { "WEBSOCKET" }.into(),
            url,
            headers,
            body: shown(&steps),
            no_redirect: r.no_redirect,
            no_cookies: r.no_cookies,
            timeout: r.timeout,
            version: r.version,
            kind,
            steps,
            hang_up: false,
        });
    }
    let content_type = crate::header(&headers, "content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut method = r.method.clone();
    let mut body = if content_type.starts_with("multipart/") {
        multipart(r, scope)?
    } else {
        plain(r, scope)?
    };
    if content_type.starts_with("application/x-www-form-urlencoded") {
        // one field a line
        let text = String::from_utf8_lossy(&body);
        body = text.lines().map(str::trim).collect::<String>().into_bytes();
    }
    let graphql = method == "GRAPHQL"
        || crate::header(&headers, "x-request-type")
            .is_some_and(|v| v.eq_ignore_ascii_case("graphql"));
    if graphql {
        headers.retain(|(n, _)| !n.eq_ignore_ascii_case("x-request-type"));
        if method == "GRAPHQL" {
            method = "POST".into();
        }
        body = graphql_body(&String::from_utf8_lossy(&body))?;
        if content_type.is_empty() {
            headers.push(("Content-Type".into(), "application/json".into()));
        }
    }
    Ok(Prepared {
        method,
        url,
        headers,
        body,
        no_redirect: r.no_redirect,
        no_cookies: r.no_cookies,
        timeout: r.timeout,
        version: r.version,
        ..Default::default()
    })
}

/// An address with the plain scheme or the encrypted one, as it had.
fn with_scheme(url: &str, plain: &str, encrypted: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let secure = ["https", "wss", "grpcs"]
        .iter()
        .any(|s| s.eq_ignore_ascii_case(scheme));
    format!("{}://{rest}", if secure { encrypted } else { plain })
}

/// The messages of a body: `===` stands between them, and
/// `=== wait-for-server` waits for an answer before the next one.
fn steps(r: &Request, scope: &Scope) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    let mut message: Vec<BodyPart> = Vec::new();
    let finish = |message: &mut Vec<BodyPart>, out: &mut Vec<Step>| -> Result<(), String> {
        let parts = std::mem::take(message);
        let file = parts.iter().any(|p| matches!(p, BodyPart::File { .. }));
        let mut bytes = Vec::new();
        for p in &parts {
            // the line ends around a file belong to the lines
            match p {
                BodyPart::Text(t) if file && t.trim().is_empty() => {}
                p => bytes.extend(part(p, scope)?),
            }
        }
        if !file {
            let text = String::from_utf8_lossy(&bytes);
            bytes = text.trim_matches(['\r', '\n']).as_bytes().to_vec();
        }
        if !bytes.is_empty() {
            out.push(Step::Send(bytes));
        }
        Ok(())
    };
    for p in &r.body {
        let BodyPart::Text(t) = p else {
            message.push(p.clone());
            continue;
        };
        let mut text = String::new();
        for line in t.split_inclusive('\n') {
            let words = match line.strip_prefix("===") {
                Some(rest) if !rest.starts_with('=') => rest.trim(),
                _ => {
                    text.push_str(line);
                    continue;
                }
            };
            message.push(BodyPart::Text(std::mem::take(&mut text)));
            finish(&mut message, &mut out)?;
            match words {
                "" => {}
                "wait-for-server" => out.push(Step::Wait),
                w => {
                    return Err(format!(
                        "\"=== {w}\" is not known: write === or === wait-for-server."
                    ))
                }
            }
        }
        if !text.is_empty() {
            message.push(BodyPart::Text(text));
        }
    }
    finish(&mut message, &mut out)?;
    Ok(out)
}

fn shown(steps: &[Step]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut between = false;
    for s in steps {
        match s {
            Step::Send(b) => {
                if between {
                    out.extend(b"===\n");
                }
                out.extend(b);
                out.push(b'\n');
                between = true;
            }
            Step::Wait => {
                out.extend(b"=== wait-for-server\n");
                between = false;
            }
        }
    }
    out.pop();
    out
}

/// The service and method an address ends with, and the `.proto` files.
fn service(r: &Request, url: &str, scope: &Scope) -> Result<Grpc, String> {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let path = path
        .split_once("://")
        .and_then(|(_, p)| p.split_once('/'))
        .map_or("", |(_, p)| p);
    let mut words = path.rsplit('/');
    let (method, service) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    if method.is_empty() || service.is_empty() {
        return Err(
            "The address of a gRPC request ends with the service and the method: host:port/package.Service/Method."
                .into(),
        );
    }
    let mut protos = Vec::new();
    for p in &r.protos {
        protos.push(scope.resolve(p)?);
    }
    let mut imports = Vec::new();
    for p in &r.import_paths {
        imports.push(scope.resolve(p)?);
    }
    Ok(Grpc {
        service: service.to_string(),
        method: method.to_string(),
        descriptors: descriptors(&protos, &imports, scope)?,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn descriptors(
    protos: &[String],
    imports: &[String],
    scope: &Scope,
) -> Result<Option<Vec<u8>>, String> {
    if protos.is_empty() {
        return Ok(None);
    }
    crate::grpc::compile(protos, imports, &|p| scope.host.read(p)).map(Some)
}

#[cfg(target_arch = "wasm32")]
fn descriptors(_: &[String], _: &[String], _: &Scope) -> Result<Option<Vec<u8>>, String> {
    Ok(None)
}

fn part(p: &BodyPart, scope: &Scope) -> Result<Vec<u8>, String> {
    Ok(match p {
        BodyPart::Text(t) => scope.resolve(t)?.into_bytes(),
        BodyPart::File { path, variables } => {
            let bytes = scope.host.read(&scope.resolve(path)?)?;
            match String::from_utf8(bytes) {
                Ok(t) if *variables => scope.resolve(&t)?.into_bytes(),
                Ok(t) => t.into_bytes(),
                Err(e) => e.into_bytes(),
            }
        }
    })
}

fn plain(r: &Request, scope: &Scope) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for p in &r.body {
        out.extend(part(p, scope)?);
    }
    Ok(out)
}

/// The lines between the parts of a multipart body end in CR LF; the
/// files are sent as they are.
fn multipart(r: &Request, scope: &Scope) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for p in &r.body {
        let bytes = part(p, scope)?;
        match p {
            BodyPart::Text(_) => {
                let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
                out.extend(text.replace('\n', "\r\n").into_bytes());
            }
            BodyPart::File { .. } => out.extend(bytes),
        }
    }
    if !out.is_empty() && !out.ends_with(b"\r\n") {
        out.extend(b"\r\n");
    }
    Ok(out)
}

/// A query, and its variables as JSON after an empty line.
fn graphql_body(text: &str) -> Result<Vec<u8>, String> {
    let mut query = text;
    let mut variables = serde_json::Value::Null;
    let mut from = 0;
    while let Some(i) = text[from..].find("\n\n") {
        let at = from + i;
        let after = text[at..].trim();
        if after.starts_with('{') {
            if let Ok(v) = serde_json::from_str(after) {
                query = &text[..at];
                variables = v;
                break;
            }
        }
        from = at + 1;
    }
    let mut out = serde_json::Map::new();
    out.insert("query".into(), query.trim().into());
    if !variables.is_null() {
        out.insert("variables".into(), variables);
    }
    serde_json::to_vec(&out).map_err(|e| e.to_string())
}

/// The address with a scheme, and with the characters escaped that may
/// not stand in one.
fn address(url: &str, host: Option<&str>) -> Result<String, String> {
    let url = url.trim();
    let full = match url.split_once("://") {
        Some((scheme, _)) if !scheme.contains(['/', '?', '#']) => {
            const KNOWN: [&str; 6] = ["http", "https", "ws", "wss", "grpc", "grpcs"];
            if !KNOWN.iter().any(|k| k.eq_ignore_ascii_case(scheme)) {
                return Err(format!(
                    "{scheme}:// cannot be sent: only http, https, ws, wss, grpc and grpcs."
                ));
            }
            url.to_string()
        }
        _ if url.starts_with('/') => match host {
            Some(h) => format!("http://{h}{url}"),
            None => {
                return Err(format!(
                    "\"{url}\" has no host: write the whole address, or a Host header."
                ))
            }
        },
        _ => format!("http://{url}"),
    };
    let start = full.find("://").map_or(0, |i| i + 3);
    if full[start..].is_empty() || full[start..].starts_with(['/', '?', '#']) {
        return Err(format!("\"{full}\" has no host."));
    }
    let path = full[start..]
        .find(['/', '?', '#'])
        .map_or(full.len(), |i| start + i);
    if full[start..path].contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err(format!("\"{}\" is not a host.", &full[start..path]));
    }
    let mut out = full[..path].to_string();
    for c in full[path..].chars() {
        if c.is_ascii_graphic() && !"\"<>\\^`{|}".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    Ok(out)
}

/// Whether a header's value is a secret.
pub fn is_secret_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "authorization" || n == "proxy-authorization" || n == "cookie" || is_secret_name(&n)
}

fn is_secret_name(n: &str) -> bool {
    let n: String = n
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    [
        "token",
        "secret",
        "password",
        "passwd",
        "apikey",
        "signature",
    ]
    .iter()
    .any(|s| n.contains(s))
        || matches!(n.as_str(), "key" | "sig" | "auth" | "code" | "pwd")
}

/// An address without the secrets written in it, for the history: the
/// password of `user:password@`, and `token=…` in the query.
pub fn without_secrets(url: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (url, None),
    };
    let start = base.find("://").map_or(0, |i| i + 3);
    let end = base[start..].find('/').map_or(base.len(), |i| start + i);
    let mut out = match base[start..end].rfind('@') {
        Some(at) => format!("{}…@{}", &base[..start], &base[start + at + 1..]),
        None => base.to_string(),
    };
    if let Some(q) = query {
        let q: Vec<String> = q
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((n, v)) if is_secret_name(n) && !v.starts_with("{{") => format!("{n}=…"),
                _ => pair.to_string(),
            })
            .collect();
        out.push('?');
        out.push_str(&q.join("&"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vars::tests::with;

    fn prep(text: &str) -> Result<Prepared, String> {
        let f = crate::parse(text);
        with(&[("host", "http://h.test")], false, |s| {
            prepare(&f.requests[0], s)
        })
    }

    #[test]
    fn fills_in_everything() {
        let p = prep("POST {{host}}/a b?q=ž&x={{port}}\nAuthorization: Basic me:{{pass}}\nContent-Length: 3\n\nhi {{name}} \n<@ a.txt\n< a.txt\n").unwrap();
        assert_eq!(p.url, "http://h.test/a%20b?q=%C5%BE&x=81");
        assert_eq!(
            p.headers,
            [(
                "Authorization".to_string(),
                "Basic bWU6c2VjcmV0".to_string()
            )]
        );
        assert_eq!(
            String::from_utf8(p.body).unwrap(),
            "hi dev \nfile http://h.test\nfile {{host}}"
        );
        assert!(prep("GET {{host}}/\nX: {{nope}}\n").is_err());
        assert!(prep("POST {{host}}/\n\n< missing\n")
            .unwrap_err()
            .contains("missing"));
        assert!(prep("GET {{host}}/\nnot a header\n")
            .unwrap_err()
            .starts_with("Line 2"));
    }

    #[test]
    fn addresses() {
        let a = |u: &str| address(u, Some("me.test"));
        assert_eq!(a("localhost:80/x").unwrap(), "http://localhost:80/x");
        assert_eq!(a("/x").unwrap(), "http://me.test/x");
        assert_eq!(
            a("a.test?u=http://b/").unwrap(),
            "http://a.test?u=http://b/"
        );
        assert_eq!(a("http://[::1]:8/%20").unwrap(), "http://[::1]:8/%20");
        assert!(a("file:///etc/passwd").is_err());
        assert!(a("http://").is_err());
        assert!(a("http://a b/").is_err());
        assert!(address("/x", None).is_err());
    }

    #[test]
    fn forms_multipart_and_graphql() {
        let p = prep("POST {{host}}\nContent-Type: application/x-www-form-urlencoded\n\na=1\n  &b={{port}}\n").unwrap();
        assert_eq!(p.body, b"a=1&b=81");
        let p = prep("POST {{host}}\nContent-Type: multipart/form-data; boundary=B\n\n--B\nContent-Disposition: form-data; name=\"f\"; filename=\"b\"\n\n< bin\n--B--\n").unwrap();
        assert_eq!(
            p.body,
            b"--B\r\nContent-Disposition: form-data; name=\"f\"; filename=\"b\"\r\n\r\n\x00\xff\x01\r\n--B--\r\n"
        );
        let p = prep("GRAPHQL {{host}}\n\nquery Q($a: Int) {\n\n  x\n}\n\n{\"a\": 1}\n").unwrap();
        assert_eq!(p.method, "POST");
        let v: serde_json::Value = serde_json::from_slice(&p.body).unwrap();
        assert_eq!(v["query"], "query Q($a: Int) {\n\n  x\n}");
        assert_eq!(v["variables"]["a"], 1);
    }

    #[test]
    fn secrets_stay_out_of_the_history() {
        assert_eq!(
            without_secrets("https://me:pw@a.test/x?api_key=1&page=2&access_token={{t}}"),
            "https://…@a.test/x?api_key=…&page=2&access_token={{t}}"
        );
        assert_eq!(without_secrets("a.test/me@x"), "a.test/me@x");
        assert!(is_secret_header("X-Api-Key") && !is_secret_header("Accept"));
    }
}
