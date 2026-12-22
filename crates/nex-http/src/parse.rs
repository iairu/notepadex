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

/// A request as written: its texts may hold `{{variables}}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    /// `# @name login`: what other requests call it.
    pub name: Option<String>,
    /// The text after its `###`.
    pub title: String,
    pub method: String,
    pub url: String,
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
    /// Parts of it that are left out: scripts are not run.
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

fn without_version(s: &str) -> &str {
    match s.rsplit_once(char::is_whitespace) {
        Some((url, v)) if v.len() > 5 && v.as_bytes()[..5].eq_ignore_ascii_case(b"HTTP/") => {
            url.trim_end()
        }
        _ => s,
    }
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

/// Skips a `{% … %}` script that starts on line `i`: the line after it.
fn skip_script(lines: &[&str], mut i: usize, end: usize) -> usize {
    while i < end {
        i += 1;
        if lines[i - 1].contains("%}") {
            break;
        }
    }
    i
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
            r.ignored.push("the script before the request".into());
            i = if t.contains("{%") {
                skip_script(lines, i, end)
            } else {
                i + 1
            };
        } else {
            break;
        }
    }
    r.line = i;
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
    let mut last = end;
    // the scripts and files that take the response are at the end
    if let Some(h) = (i..end).find(|&l| is_handler(lines, l, end)) {
        last = h;
        r.ignored.push("what is done with the response".into());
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

/// Whether what takes the response (`> {% … %}`, `> file.js`, `>> file`,
/// `<> file`) starts on line `i`, with nothing else after it.
fn is_handler(lines: &[&str], i: usize, end: usize) -> bool {
    let one = |i: usize| -> Option<usize> {
        let t = lines[i];
        if t.starts_with("> {%") {
            Some(skip_script(lines, i, end))
        } else if (t.starts_with("> ") && t.trim_end().ends_with(".js"))
            || t.starts_with(">> ")
            || t.starts_with(">>! ")
            || t.starts_with("<> ")
        {
            Some(i + 1)
        } else {
            None
        }
    };
    let Some(mut i) = one(i) else {
        return false;
    };
    while i < end {
        if lines[i].trim().is_empty() {
            i += 1;
        } else {
            match one(i) {
                Some(next) => i = next,
                None => return false,
            }
        }
    }
    true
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
