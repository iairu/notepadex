//! `.http` files: requests with `###` between them.
//!
//! ```http
//! @host = https://api.example.com
//!
//! ### Log in
//! # @name login
//! POST {{host}}/login HTTP/1.1
//! Content-Type: application/json
//!
//! {"user": "me"}
//!
//! ###
//! GET {{host}}/items
//!     ?page=2
//! Authorization: Bearer {{login.response.body.$.token}}
//! ```

/// A piece of a request's body.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyPart {
    Text(String),
    /// `< ./file` sends the file as it is; `<@ ./file` fills in its
    /// variables first.
    File {
        path: String,
        variables: bool,
    },
}

pub type Body = Vec<BodyPart>;

/// JavaScript before a request (`< {% … %}`) or on its response
/// (`> {% … %}`).
#[derive(Debug, Clone, PartialEq)]
pub enum Script {
    Inline {
        text: String,
        /// The line of its `{%`.
        line: usize,
    },
    /// `> ./check.js`
    File(String),
}

/// The version of HTTP a request asks for, after its address.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Version {
    /// HTTP/2 where an `https` server has it, HTTP/1.1 otherwise.
    #[default]
    Any,
    Http1,
    /// HTTP/2 or nothing, without encryption too.
    Http2,
}

/// A request as written: its texts may hold `{{variables}}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    /// `# @name login`: what other requests call it.
    pub name: Option<String>,
    /// The text after its `###`.
    pub title: String,
    pub method: String,
    pub url: String,
    pub version: Version,
    pub headers: Vec<(String, String)>,
    pub body: Body,
    /// `# @no-redirect`.
    pub no_redirect: bool,
    /// `# @no-cookie-jar`.
    pub no_cookies: bool,
    /// `# @timeout 5`, in seconds.
    pub timeout: Option<f32>,
    /// The line of the method and address.
    pub line: usize,
    /// The lines from its `###` up to the next one.
    pub start: usize,
    pub end: usize,
    /// `# @proto ./api.proto`: where a gRPC service is described.
    pub protos: Vec<String>,
    /// `# @import-path ./protos`: where their imports are looked for.
    pub import_paths: Vec<String>,
    /// The scripts that run before it is sent.
    pub before: Vec<Script>,
    /// The scripts that get the response.
    pub after: Vec<Script>,
    /// Parts of it that are left out.
    pub ignored: Vec<String>,
    /// Lines that make no sense.
    pub errors: Vec<(usize, String)>,
}

impl Request {
    /// What a list calls it.
    pub fn label(&self) -> String {
        match &self.name {
            Some(n) => n.clone(),
            None if !self.title.is_empty() => self.title.clone(),
            None => format!("{} {}", self.method, self.url),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        crate::header(&self.headers, name)
    }
}

/// What a file holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HttpFile {
    /// `@name = value`, in order; a later one replaces an earlier one.
    pub variables: Vec<(String, String)>,
    pub requests: Vec<Request>,
}

impl HttpFile {
    /// The request that `line` belongs to; between two, the one above.
    pub fn at_line(&self, line: usize) -> Option<usize> {
        self.requests
            .iter()
            .position(|r| (r.start..r.end).contains(&line))
            .or_else(|| self.requests.iter().rposition(|r| r.start <= line))
            .or(if self.requests.is_empty() {
                None
            } else {
                Some(0)
            })
    }

    pub fn named(&self, name: &str) -> Option<usize> {
        self.requests
            .iter()
            .position(|r| r.name.as_deref() == Some(name))
    }
}

pub const METHODS: &[&str] = &[
    "GET",
    "POST",
    "PUT",
    "PATCH",
    "DELETE",
    "HEAD",
    "OPTIONS",
    "TRACE",
    "CONNECT",
    "PROPFIND",
    "PROPPATCH",
    "MKCOL",
    "COPY",
    "MOVE",
    "LOCK",
    "UNLOCK",
    "REPORT",
    "SEARCH",
    "PURGE",
    "QUERY",
    "GRAPHQL",
    "WEBSOCKET",
    "GRPC",
];

/// A `#` or `//` comment's text.
fn comment(line: &str) -> Option<&str> {
    let t = line.trim_start();
    t.strip_prefix("//")
        .or_else(|| t.strip_prefix('#'))
        .map(|c| c.trim_start_matches('#').trim())
}

/// `@name = value` of a file variable.
pub fn variable(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.trim().strip_prefix('@')?.split_once('=')?;
    let name = name.trim();
    let ok = !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || "{}=".contains(c));
    ok.then(|| (name, value.trim()))
}

/// A request line's method and address (without `HTTP/1.1`).
pub fn request_line(line: &str) -> (String, String) {
    let line = line.trim();
    let (method, rest) = match line.split_once(char::is_whitespace) {
        Some((m, rest))
            if METHODS.iter().any(|k| k.eq_ignore_ascii_case(m))
                || (m.len() > 1 && m.chars().all(|c| c.is_ascii_uppercase() || c == '-')) =>
        {
            (m.to_ascii_uppercase(), rest.trim())
        }
        None if METHODS.contains(&line) => (line.to_string(), ""),
        _ => ("GET".to_string(), line),
    };
    (method, without_version(rest).to_string())
}

/// The address, and the `HTTP/2` after it.
fn split_version(s: &str) -> (&str, Option<&str>) {
    // as the JetBrains client writes it
    let t = s.trim_end();
    let known = " (prior knowledge)";
    let t = match t.len().checked_sub(known.len()) {
        Some(i) if t.is_char_boundary(i) && t[i..].eq_ignore_ascii_case(known) => &t[..i],
        _ => t,
    };
    match t.rsplit_once(char::is_whitespace) {
        Some((url, v)) if v.len() > 5 && v.as_bytes()[..5].eq_ignore_ascii_case(b"HTTP/") => {
            (url.trim_end(), Some(&v[5..]))
        }
        _ => (s, None),
    }
}

fn without_version(s: &str) -> &str {
    split_version(s).0
}

fn is_header_name(n: &str) -> bool {
    !n.is_empty()
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Reads a file. Nothing in it is an error for the whole: what cannot be
/// read is in [`Request::errors`].
pub fn parse(text: &str) -> HttpFile {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut file = HttpFile::default();
    let mut start = 0;
    while start < lines.len() {
        let mut end = start + 1;
        while end < lines.len() && !lines[end].starts_with("###") {
            end += 1;
        }
        block(&lines, start, end, &mut file);
        start = end;
    }
    file
}

/// The `{% … %}` script that starts on line `i`, and the line after it.
fn inline_script(lines: &[&str], i: usize, end: usize) -> (Script, usize) {
    let mut text = String::new();
    let mut at = i;
    let mut rest = lines[i].split_once("{%").map_or("", |(_, r)| r);
    loop {
        at += 1;
        if let Some((code, _)) = rest.split_once("%}") {
            text.push_str(code);
            break;
        }
        text.push_str(rest);
        text.push('\n');
        if at >= end {
            break;
        }
        rest = lines[at];
    }
    (Script::Inline { text, line: i }, at)
}

fn block(lines: &[&str], start: usize, end: usize, file: &mut HttpFile) {
    let mut r = Request {
        start,
        end,
        ..Default::default()
    };
    let mut i = start;
    if lines[i].starts_with("###") {
        r.title = lines[i].trim_start_matches('#').trim().to_string();
        i += 1;
    }
    // comments, variables and settings before the request line
    loop {
        if i >= end {
            return;
        }
        let line = lines[i];
        let t = line.trim();
        if t.is_empty() {
            i += 1;
        } else if let Some(c) = comment(line) {
            directive(c, i, &mut r);
            i += 1;
        } else if let Some((n, v)) = variable(line) {
            file.variables.push((n.to_string(), v.to_string()));
            i += 1;
        } else if t.starts_with("< ") || t.starts_with("<{") {
            if t.contains("{%") {
                let (script, next) = inline_script(lines, i, end);
                r.before.push(script);
                i = next;
            } else {
                r.before.push(Script::File(t[1..].trim_start().to_string()));
                i += 1;
            }
        } else {
            break;
        }
    }
    r.line = i;
    // the scripts and files that take the response are at the end
    let mut last = end;
    if let Some((h, handlers)) = (i + 1..end).find_map(|l| Some((l, handlers(lines, l, end)?))) {
        last = h;
        for h in handlers {
            match h {
                Handler::Run(s) => r.after.push(s),
                Handler::Save => r
                    .ignored
                    .push("writing the response to a file (use Save…)".into()),
                Handler::Compare => r.ignored.push("the response to compare with".into()),
            }
        }
    }
    let end = last;
    if lines[i].trim_start().starts_with("curl ") {
        curl_block(lines, i, end, r, file);
        return;
    }
    let mut target = lines[i].trim().to_string();
    i += 1;
    // the query may go on in the next lines
    while i < end {
        let t = lines[i].trim();
        if t.starts_with('?') || t.starts_with('&') {
            // HTTP/1.1 may stand after the last of them
            target = format!("{}{t}", without_version(&target));
            i += 1;
        } else {
            break;
        }
    }
    (r.method, r.url) = request_line(&target);
    r.version = match split_version(&target).1 {
        Some("2" | "2.0") => Version::Http2,
        Some("1.0" | "1.1" | "1") => Version::Http1,
        Some(v) => {
            r.errors.push((
                r.line,
                format!("HTTP/{v} is not known here: write HTTP/1.1 or HTTP/2, or nothing."),
            ));
            Version::Any
        }
        None => Version::Any,
    };
    if r.url.is_empty() {
        r.errors
            .push((r.line, "The request has no address.".into()));
    }
    // headers, up to the first empty line
    while i < end && !lines[i].trim().is_empty() {
        let line = lines[i];
        if let Some(c) = comment(line) {
            directive(c, i, &mut r);
        } else {
            match line.split_once(':') {
                Some((n, v)) if is_header_name(n.trim()) => {
                    r.headers.push((n.trim().to_string(), v.trim().to_string()));
                }
                _ => r.errors.push((
                    i,
                    format!(
                        "\"{}\" is not a header (Name: value). An empty line starts the body.",
                        line.trim()
                    ),
                )),
            }
        }
        i += 1;
    }
    while last > i && lines[last - 1].trim().is_empty() {
        last -= 1;
    }
    while i < last && lines[i].trim().is_empty() {
        i += 1;
    }
    r.body = body(&lines[i.min(last)..last]);
    file.requests.push(r);
}

fn directive(c: &str, line: usize, r: &mut Request) {
    let Some(rest) = c.strip_prefix('@') else {
        return;
    };
    let (key, value) = rest
        .split_once(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or((rest, ""));
    let value = value.trim_matches(|c: char| c.is_whitespace() || c == '=');
    match key {
        "name" if !value.is_empty() => r.name = Some(value.to_string()),
        "no-redirect" => r.no_redirect = true,
        "no-cookie-jar" => r.no_cookies = true,
        "proto" if !value.is_empty() => r.protos.push(value.to_string()),
        "import-path" if !value.is_empty() => r.import_paths.push(value.to_string()),
        "timeout" | "connection-timeout" => {
            let number = value.split_whitespace().next().unwrap_or("");
            let (number, scale) = match number.strip_suffix("ms") {
                Some(n) => (n, 0.001),
                None => (number.trim_end_matches('s'), 1.0),
            };
            match number.parse::<f32>() {
                Ok(n) if n.is_finite() && n > 0.0 => r.timeout = Some(n * scale),
                _ => r.errors.push((
                    line,
                    format!("\"{value}\" is not a timeout: write seconds."),
                )),
            }
        }
        _ => {}
    }
}

/// What is done with a response.
enum Handler {
    Run(Script),
    /// `>> file`
    Save,
    /// `<> file`
    Compare,
}

/// What takes the response (`> {% … %}`, `> file.js`, `>> file`,
/// `<> file`), when it starts on line `i` and nothing else follows.
fn handlers(lines: &[&str], mut i: usize, end: usize) -> Option<Vec<Handler>> {
    let mut out = Vec::new();
    while i < end {
        let t = lines[i];
        i += 1;
        if t.starts_with("> {%") {
            let (script, next) = inline_script(lines, i - 1, end);
            out.push(Handler::Run(script));
            i = next;
        } else if t.starts_with("> ") && t.trim_end().ends_with(".js") {
            out.push(Handler::Run(Script::File(t[2..].trim().to_string())));
        } else if t.starts_with(">> ") || t.starts_with(">>! ") {
            out.push(Handler::Save);
        } else if t.starts_with("<> ") {
            out.push(Handler::Compare);
        } else if out.is_empty() || !t.trim().is_empty() {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn body(lines: &[&str]) -> Body {
    let mut out: Body = Vec::new();
    let mut text = String::new();
    for (n, line) in lines.iter().enumerate() {
        if n > 0 {
            text.push('\n');
        }
        match file_line(line) {
            Some((path, variables)) => {
                if !text.is_empty() {
                    out.push(BodyPart::Text(std::mem::take(&mut text)));
                }
                out.push(BodyPart::File {
                    path: path.to_string(),
                    variables,
                });
            }
            None => text.push_str(line),
        }
    }
    if !text.is_empty() {
        out.push(BodyPart::Text(text));
    }
    out
}

/// `< ./file` and `<@ ./file` (`<@utf8 ./file` too). A `<` before
/// anything that is not a path is XML or HTML.
fn file_line(line: &str) -> Option<(&str, bool)> {
    let rest = line.strip_prefix('<')?;
    let (rest, variables) = match rest.strip_prefix('@') {
        Some(r) => (r.trim_start_matches(|c: char| !c.is_whitespace()), true),
        None => (rest, false),
    };
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let path = rest.trim();
    (!path.is_empty()).then_some((path, variables))
}

/// A cURL command in place of a request.
fn curl_block(lines: &[&str], i: usize, end: usize, mut r: Request, file: &mut HttpFile) {
    match crate::curl::from_curl(&lines[i..end].join("\n")) {
        Ok(c) => {
            r.method = c.method;
            r.url = c.url;
            r.headers = c.headers;
            r.body = c.body;
            r.timeout = r.timeout.or(c.timeout);
            r.version = c.version;
            r.ignored.extend(c.ignored);
        }
        Err(e) => {
            r.method = "GET".into();
            r.errors.push((i, e));
        }
    }
    file.requests.push(r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_requests() {
        let f = parse(
            "@host = https://a.test\r\n@v=2\n\n### Log in\n# @name login\n// @timeout 2.5\nPOST {{host}}/login HTTP/1.1\r\nContent-Type: application/json\n# a comment\nX-A:b\n\n{\"a\": 1,\n\n\"b\": 2}\n\n\n### \nhttps://a.test/x\n  ?a=1\n  &b=2 HTTP/1.1\nAccept: */*\n",
        );
        assert_eq!(
            f.variables,
            [
                ("host".to_string(), "https://a.test".to_string()),
                ("v".to_string(), "2".to_string())
            ]
        );
        let r = &f.requests[0];
        assert_eq!(
            (r.method.as_str(), r.url.as_str()),
            ("POST", "{{host}}/login")
        );
        assert_eq!(r.name.as_deref(), Some("login"));
        assert_eq!(r.title, "Log in");
        assert_eq!(r.timeout, Some(2.5));
        assert_eq!(r.headers.len(), 2);
        assert_eq!(r.header("x-a"), Some("b"));
        assert_eq!(
            r.body,
            [BodyPart::Text("{\"a\": 1,\n\n\"b\": 2}".to_string())]
        );
        assert_eq!((r.start, r.line, r.end), (3, 6, 16));
        assert!(r.errors.is_empty());
        let r = &f.requests[1];
        assert_eq!(
            (r.method.as_str(), r.url.as_str()),
            ("GET", "https://a.test/x?a=1&b=2")
        );
        assert_eq!(f.requests.len(), 2);
        assert_eq!(f.at_line(0), Some(0));
        assert_eq!(f.at_line(8), Some(0));
        assert_eq!(f.at_line(18), Some(1));
        assert_eq!(f.named("login"), Some(0));
    }

    #[test]
    fn files_xml_and_scripts_in_bodies() {
        let f = parse(
            "POST http://a/\nContent-Type: text/xml\n\n<a>\n< ./part.xml\n</a>\n<@ ./vars.json\n\n> {%\n  client.test()\n%}\n\n>> out.json\n",
        );
        let r = &f.requests[0];
        assert_eq!(
            r.body,
            [
                BodyPart::Text("<a>\n".into()),
                BodyPart::File {
                    path: "./part.xml".into(),
                    variables: false
                },
                BodyPart::Text("\n</a>\n".into()),
                BodyPart::File {
                    path: "./vars.json".into(),
                    variables: true
                },
            ]
        );
        assert_eq!(r.ignored.len(), 1);
        assert_eq!(
            r.after,
            [Script::Inline {
                text: "\n  client.test()\n".into(),
                line: 8
            }]
        );
        // a quoted line is a body, not a handler
        let f = parse("POST http://a/\n\n>> quoted\nmore\n");
        assert_eq!(
            f.requests[0].body,
            [BodyPart::Text(">> quoted\nmore".into())]
        );
        // a script before the request
        let f = parse("### x\n< {%\n request.x()\n%}\nGET http://a/\n");
        assert_eq!(f.requests[0].url, "http://a/");
    }

    #[test]
    fn odd_files() {
        assert!(parse("").requests.is_empty());
        assert_eq!(parse("").at_line(0), None);
        assert!(parse("###\n###\n# only\n@a=b\n").requests.is_empty());
        let f = parse("GET\n");
        assert_eq!(f.requests[0].errors.len(), 1);
        let f = parse("GET http://a/\n{\"no\"}\n");
        assert_eq!(f.requests[0].errors.len(), 1);
        assert_eq!(request_line("get http://a/ http/2").0, "GET");
        assert_eq!(request_line("get http://a/ http/2").1, "http://a/");
        assert_eq!(request_line("M-SEARCH http://a/").0, "M-SEARCH");
        // a multi-byte word where HTTP/ would be
        assert_eq!(request_line("GET http://a/ žžžžž").1, "http://a/ žžžžž");
    }

    #[test]
    fn a_curl_command_is_a_request() {
        let f = parse("### c\ncurl -X PUT 'http://a/' \\\n  -H 'A: b'\n\n###\nGET http://b/\n");
        assert_eq!(f.requests.len(), 2);
        assert_eq!(f.requests[0].method, "PUT");
        assert_eq!(f.requests[0].header("a"), Some("b"));
    }
}
