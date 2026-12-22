//! A request with its variables filled in, ready to be sent.

use crate::parse::{BodyPart, Request};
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
    let url = address(&scope.resolve(&r.url)?, crate::header(&headers, "host"))?;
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
    })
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
            if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
                return Err(format!("{scheme}:// cannot be sent: only http and https."));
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
