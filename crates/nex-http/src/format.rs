//! Responses as they are shown.

/// Bytes as text, in the `charset` of a content type; without one, UTF-8
/// (or what a byte order mark says).
pub fn decode(bytes: &[u8], content_type: Option<&str>) -> String {
    let label = content_type.and_then(|c| {
        c.split(';').skip(1).find_map(|p| {
            let (n, v) = p.split_once('=')?;
            n.trim()
                .eq_ignore_ascii_case("charset")
                .then(|| v.trim().trim_matches('"').to_string())
        })
    });
    let encoding = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

/// What kind of text a body is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Json,
    Xml,
    Html,
    Css,
    JavaScript,
    Yaml,
    Markdown,
    Text,
    Image,
    Binary,
}

impl Kind {
    /// The name of its language in NotepadEX.
    pub fn language(self) -> &'static str {
        match self {
            Kind::Json => "json",
            Kind::Xml => "xml",
            Kind::Html => "html",
            Kind::Css => "css",
            Kind::JavaScript => "javascript.js",
            Kind::Yaml => "yaml",
            _ => "normal",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Kind::Json => "json",
            Kind::Xml => "xml",
            Kind::Html => "html",
            Kind::Css => "css",
            Kind::JavaScript => "js",
            Kind::Yaml => "yaml",
            Kind::Markdown => "md",
            Kind::Text => "txt",
            Kind::Image => "png",
            Kind::Binary => "bin",
        }
    }
}

pub fn kind(content_type: Option<&str>, body: &[u8]) -> Kind {
    let t = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let text = |k: Kind| {
        // whatever it says it is, zeros are not text
        if body.iter().take(4096).any(|b| *b == 0) && !t.contains("charset") {
            Kind::Binary
        } else {
            k
        }
    };
    let sub = t.rsplit('/').next().unwrap_or("");
    if sub == "json" || sub.ends_with("+json") || sub == "x-ndjson" {
        return text(Kind::Json);
    }
    // the messages of gRPC are JSON by the time they get here
    if t == "application/grpc" || t.starts_with("application/grpc+") {
        return Kind::Json;
    }
    if t == "image/svg+xml" || sub == "xml" || sub.ends_with("+xml") && sub != "xhtml+xml" {
        return text(Kind::Xml);
    }
    if t.starts_with("image/") {
        return Kind::Image;
    }
    match sub {
        "html" | "xhtml+xml" => return text(Kind::Html),
        "css" => return text(Kind::Css),
        "javascript" | "x-javascript" | "ecmascript" => return text(Kind::JavaScript),
        "yaml" | "x-yaml" => return text(Kind::Yaml),
        "markdown" => return text(Kind::Markdown),
        "x-www-form-urlencoded" | "graphql" | "event-stream" => return text(Kind::Text),
        _ => {}
    }
    if t.starts_with("text/") {
        return sniff(body, Kind::Text);
    }
    if t.starts_with("audio/") || t.starts_with("video/") || t.starts_with("font/") {
        return Kind::Binary;
    }
    sniff(body, Kind::Text)
}

/// JSON served as plain text, and text served as bytes.
fn sniff(body: &[u8], text: Kind) -> Kind {
    let head = &body[..body.len().min(4096)];
    let cut_short = |e: std::str::Utf8Error| e.error_len().is_none() && head.len() < body.len();
    let utf8 = match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => cut_short(e),
    };
    if head.contains(&0) || !utf8 {
        return Kind::Binary;
    }
    let first = head.iter().find(|b| !b.is_ascii_whitespace());
    if matches!(first, Some(b'{' | b'['))
        && serde_json::from_slice::<serde::de::IgnoredAny>(body).is_ok()
    {
        return Kind::Json;
    }
    text
}

/// More than this is not made of a text, in bytes: one nested thousands of
/// levels deep would otherwise get a gigabyte of spaces.
const MOST: usize = 128 << 20;

/// A text laid out to be read: JSON and XML indented. Anything that is
/// not valid stays as it came, and so does what would get enormous.
pub fn pretty(text: &str, kind: Kind) -> String {
    match kind {
        Kind::Json => pretty_json(text).unwrap_or_else(|| text.to_string()),
        Kind::Xml => pretty_xml(text).unwrap_or_else(|| text.to_string()),
        _ => text.to_string(),
    }
}

/// Indents JSON. The keys keep their order and the numbers every digit,
/// because only the spaces between them change.
pub fn pretty_json(text: &str) -> Option<String> {
    let mut stream = serde_json::Deserializer::from_str(text).into_iter::<serde::de::IgnoredAny>();
    let mut out = String::with_capacity(text.len() * 3 / 2);
    // more than one value: a line each (NDJSON)
    let mut from = 0;
    while let Some(v) = stream.next() {
        v.ok()?;
        let to = stream.byte_offset();
        if !out.is_empty() {
            out.push('\n');
        }
        indent_json(text[from..to].trim(), &mut out)?;
        from = to;
    }
    (!out.is_empty()).then_some(out)
}

const SPACES: &str = "                                                                ";

/// A new line, `depth` levels in; `None` when that is too much.
fn new_line(out: &mut String, depth: usize) -> Option<()> {
    if out.len() + 2 * depth > MOST {
        return None;
    }
    out.push('\n');
    let mut left = 2 * depth;
    while left > 0 {
        let some = left.min(SPACES.len());
        out.push_str(&SPACES[..some]);
        left -= some;
    }
    Some(())
}

fn indent_json(text: &str, out: &mut String) -> Option<()> {
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(char::is_ascii_whitespace) {
                    chars.next();
                }
                match chars.peek() {
                    Some('}' | ']') => out.extend(chars.next()),
                    _ => {
                        depth += 1;
                        new_line(out, depth)?;
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                new_line(out, depth)?;
                out.push(c);
            }
            ',' => {
                out.push(c);
                new_line(out, depth)?;
            }
            ':' => out.push_str(": "),
            c if c.is_ascii_whitespace() => {}
            c => out.push(c),
        }
    }
    Some(())
}

/// Indents XML whose elements hold either text or elements. With both in
/// one (as in prose) the spaces mean something: `None`.
pub fn pretty_xml(text: &str) -> Option<String> {
    #[derive(PartialEq, Clone, Copy)]
    enum Last {
        None,
        Open,
        Text,
        Other,
    }
    let mut out = String::with_capacity(text.len() * 3 / 2);
    let mut open: Vec<&str> = Vec::new();
    let mut last = Last::None;
    let mut rest = text.trim();
    while !rest.is_empty() {
        let indent = |out: &mut String, depth: usize| match out.is_empty() {
            true => Some(()),
            false => new_line(out, depth),
        };
        if !rest.starts_with('<') || rest.starts_with("<![CDATA[") {
            let end = if rest.starts_with('<') {
                rest.find("]]>")? + 3
            } else {
                rest.find('<')?
            };
            let t = &rest[..end];
            rest = &rest[end..];
            if t.trim().is_empty() {
                // the spaces of <a> </a> are its text
                if last == Last::Open && rest.starts_with("</") {
                    out.push_str(t);
                    last = Last::Text;
                }
                continue;
            }
            if !matches!(last, Last::Open | Last::Text) || open.is_empty() {
                return None;
            }
            out.push_str(t);
            last = Last::Text;
            continue;
        }
        let end = if rest.starts_with("<!--") {
            rest.find("-->")? + 3
        } else if rest.starts_with("<?") {
            rest.find("?>")? + 2
        } else if rest.starts_with("<!") {
            let e = rest.find('>')? + 1;
            // a DTD of its own
            if rest[..e].contains('[') {
                return None;
            }
            e
        } else {
            tag_end(rest)?
        };
        let tag = &rest[..end];
        rest = &rest[end..];
        if let Some(name) = tag.strip_prefix("</") {
            let name = name.trim_end_matches('>').trim();
            if open.pop()? != name {
                return None;
            }
            if last == Last::Other {
                indent(&mut out, open.len())?;
            }
            out.push_str(tag);
            last = Last::Other;
            continue;
        }
        if last == Last::Text {
            return None;
        }
        indent(&mut out, open.len())?;
        out.push_str(tag);
        if tag.starts_with("<!") || tag.starts_with("<?") || tag.ends_with("/>") {
            last = Last::Other;
        } else {
            let name = tag[1..tag.len() - 1].split_whitespace().next()?;
            open.push(name);
            last = Last::Open;
        }
    }
    (open.is_empty() && !out.is_empty()).then_some(out)
}

/// The end of a tag; a `>` in an attribute does not end it.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// `1.2 KB`.
pub fn size(bytes: usize) -> String {
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    }
}

/// `85 ms`, `1.24 s`.
pub fn duration(millis: u64) -> String {
    if millis < 1000 {
        format!("{millis} ms")
    } else {
        format!("{:.2} s", millis as f64 / 1000.0)
    }
}

/// The first bytes in hexadecimal, sixteen a line.
pub fn hex(bytes: &[u8], limit: usize) -> String {
    let mut out = String::new();
    for (n, row) in bytes[..bytes.len().min(limit)].chunks(16).enumerate() {
        let h: Vec<String> = row.iter().map(|b| format!("{b:02X}")).collect();
        let t: String = row
            .iter()
            .map(|b| {
                if (32..127).contains(b) {
                    *b as char
                } else {
                    '.'
                }
            })
            .collect();
        out.push_str(&format!("{:08X}  {:<47}  {t}\n", n * 16, h.join(" ")));
    }
    if bytes.len() > limit {
        out.push_str(&format!("… {} more\n", size(bytes.len() - limit)));
    }
    out
}

/// The usual reason for a status, where the server (or HTTP/2) gave none.
pub fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        418 => "I'm a teapot",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keeps_its_order_and_numbers() {
        assert_eq!(
            pretty_json(r#"{"b":1.10,"a":[],"n":12345678901234567890123,"s":"a\",{","o":{"x":[1, 2]}}"#)
                .unwrap(),
            "{\n  \"b\": 1.10,\n  \"a\": [],\n  \"n\": 12345678901234567890123,\n  \"s\": \"a\\\",{\",\n  \"o\": {\n    \"x\": [\n      1,\n      2\n    ]\n  }\n}"
        );
        assert_eq!(pretty_json("{ }\n[1]").unwrap(), "{}\n[\n  1\n]");
        assert_eq!(pretty_json("{\"a\":"), None);
        assert_eq!(pretty("nope", Kind::Json), "nope");
    }

    #[test]
    fn xml_is_indented_unless_it_is_prose() {
        assert_eq!(
            pretty_xml("<?xml version=\"1.0\"?><a x='>'><b>t &amp; u</b><c/><!-- n --><d></d></a>")
                .unwrap(),
            "<?xml version=\"1.0\"?>\n<a x='>'>\n  <b>t &amp; u</b>\n  <c/>\n  <!-- n -->\n  <d></d>\n</a>"
        );
        assert_eq!(pretty_xml("<p>some <b>bold</b> text</p>"), None);
        assert_eq!(pretty_xml("<p><b>bold</b> text</p>"), None);
        assert_eq!(pretty_xml("<a><b></a>"), None);
        assert_eq!(pretty_xml("<a"), None);
        assert_eq!(pretty_xml("<>"), None);
    }

    /// Damaged files: each level is indented further than the one before.
    #[test]
    fn what_is_nested_too_deep_stays_as_it_is() {
        let json = |n| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
        let xml = |n| format!("{}{}", "<a>".repeat(n), "</a>".repeat(n));
        assert!(pretty_json(&json(1_000)).is_some() && pretty_xml(&xml(1_000)).is_some());
        for (text, kind) in [(json(20_000), Kind::Json), (xml(20_000), Kind::Xml)] {
            assert!(pretty(&text, kind) == text);
        }
    }

    #[test]
    fn kinds_and_character_sets() {
        assert_eq!(
            kind(Some("application/problem+json; a=b"), b"{}"),
            Kind::Json
        );
        assert_eq!(kind(Some("text/plain"), b" [1]"), Kind::Json);
        assert_eq!(kind(Some("text/plain"), b"[x"), Kind::Text);
        assert_eq!(kind(Some("image/png"), b""), Kind::Image);
        assert_eq!(kind(Some("image/svg+xml"), b"<svg/>"), Kind::Xml);
        assert_eq!(kind(None, b"\x00\x01"), Kind::Binary);
        assert_eq!(kind(None, b""), Kind::Text);
        assert_eq!(
            decode(b"\xe8", Some("text/plain; charset=\"iso-8859-2\"")),
            "č"
        );
        assert_eq!(decode("č".as_bytes(), None), "č");
        assert_eq!(size(1536), "1.5 KB");
        assert!(hex(&[65; 20], 17).ends_with("A\n… 3 B more\n"));
    }
}
