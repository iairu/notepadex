//! What a kernel shows for a cell: nbformat's outputs.

use base64::Engine;
use serde_json::{json, Map, Value};

/// One output of a cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// Text written to `stdout` or `stderr`.
    Stream { name: String, text: String },
    /// A value or a picture: `execute_result` (with the count of its
    /// cell) or `display_data`, as a bundle of MIME types.
    Data {
        data: Map<String, Value>,
        metadata: Value,
        execution_count: Option<u64>,
    },
    Error {
        ename: String,
        evalue: String,
        traceback: Vec<String>,
    },
}

/// A row of an output as text, for the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub kind: RowKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Stdout,
    Stderr,
    Result,
    /// A picture or other output with no text: a description of it.
    Media,
    Error,
}

/// A notebook's multiline string: a string, or a list of lines.
pub fn join_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

/// A multiline string as notebooks keep it: its lines, each with its
/// `\n` but the last.
pub fn split_text(s: &str) -> Value {
    Value::Array(
        s.split_inclusive('\n')
            .map(|l| Value::String(l.to_string()))
            .collect(),
    )
}

impl Output {
    /// An output of a notebook cell.
    pub fn from_json(v: &Value) -> Option<Output> {
        let o = v.as_object()?;
        match o.get("output_type")?.as_str()? {
            "stream" => Some(Output::Stream {
                name: o
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("stdout")
                    .to_string(),
                text: join_text(o.get("text")?),
            }),
            t @ ("execute_result" | "display_data") => Some(Output::Data {
                data: joined_bundle(o.get("data")?),
                metadata: o.get("metadata").cloned().unwrap_or_else(|| json!({})),
                execution_count: if t == "execute_result" {
                    Some(
                        o.get("execution_count")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                    )
                } else {
                    None
                },
            }),
            "error" => Some(Output::Error {
                ename: str_of(o.get("ename")),
                evalue: str_of(o.get("evalue")),
                traceback: o
                    .get("traceback")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            _ => None,
        }
    }

    /// The output as a notebook keeps it.
    pub fn to_json(&self) -> Value {
        match self {
            Output::Stream { name, text } => json!({
                "name": name,
                "output_type": "stream",
                "text": split_text(text),
            }),
            Output::Data {
                data,
                metadata,
                execution_count,
            } => {
                let mut bundle = Map::new();
                for (k, v) in data {
                    let v = match v {
                        // text types are kept as lists of lines
                        Value::String(s) if is_text_type(k) => split_text(s),
                        v => v.clone(),
                    };
                    bundle.insert(k.clone(), v);
                }
                match execution_count {
                    Some(n) => json!({
                        "data": bundle,
                        "execution_count": n,
                        "metadata": metadata,
                        "output_type": "execute_result",
                    }),
                    None => json!({
                        "data": bundle,
                        "metadata": metadata,
                        "output_type": "display_data",
                    }),
                }
            }
            Output::Error {
                ename,
                evalue,
                traceback,
            } => json!({
                "ename": ename,
                "evalue": evalue,
                "output_type": "error",
                "traceback": traceback,
            }),
        }
    }

    /// An output from a kernel's IOPub message.
    pub fn from_message(msg_type: &str, content: &Value) -> Option<Output> {
        match msg_type {
            "stream" => Some(Output::Stream {
                name: str_of(content.get("name")),
                text: str_of(content.get("text")),
            }),
            "execute_result" | "display_data" => Some(Output::Data {
                data: joined_bundle(content.get("data")?),
                metadata: content
                    .get("metadata")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
                execution_count: (msg_type == "execute_result").then(|| {
                    content
                        .get("execution_count")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                }),
            }),
            "error" => Output::from_json(&{
                let mut c = content.clone();
                c["output_type"] = json!("error");
                c
            }),
            _ => None,
        }
    }

    /// A value shown as `text/plain` (the built-in REPL's results).
    pub fn plain(text: impl Into<String>, execution_count: Option<u64>) -> Output {
        let mut data = Map::new();
        data.insert("text/plain".into(), Value::String(text.into()));
        Output::Data {
            data,
            metadata: json!({}),
            execution_count,
        }
    }

    /// The text rows the editor shows for it.
    pub fn rows(&self) -> Vec<Row> {
        self.first_rows(usize::MAX).0
    }

    /// The first `most` rows, and how many there are: what shows of a long
    /// output, without reading all of it each time it grows.
    pub fn first_rows(&self, most: usize) -> (Vec<Row>, usize) {
        if let Output::Stream { name, text } = self {
            let text = text.strip_suffix('\n').unwrap_or(text);
            let count = 1 + text.bytes().filter(|b| *b == b'\n').count();
            let end = match most {
                0 => 0,
                n => text
                    .match_indices('\n')
                    .nth(n - 1)
                    .map_or(text.len(), |m| m.0),
            };
            let kind = match name.as_str() {
                "stderr" => RowKind::Stderr,
                _ => RowKind::Stdout,
            };
            let first = if most == 0 {
                Vec::new()
            } else {
                terminal_lines(&text[..end])
            };
            let rows = first.into_iter().map(|text| Row { text, kind });
            return (rows.collect(), count);
        }
        let mut rows = self.all_rows();
        let count = rows.len();
        rows.truncate(most);
        (rows, count)
    }

    fn all_rows(&self) -> Vec<Row> {
        let rows = |text: &str, kind| -> Vec<Row> {
            terminal_lines(text)
                .into_iter()
                .map(|text| Row { text, kind })
                .collect()
        };
        match self {
            Output::Stream { .. } => Vec::new(),
            Output::Data { data, .. } => {
                let mut out = Vec::new();
                if let Some((mime, size)) = self.image() {
                    let size = size
                        .map(|(w, h)| format!(" {w}\u{d7}{h}"))
                        .unwrap_or_default();
                    out.push(Row {
                        text: format!("[{mime}{size}]"),
                        kind: RowKind::Media,
                    });
                }
                match data.get("text/plain").and_then(Value::as_str) {
                    // a figure's text/plain is "<Figure size ...>": the picture says more
                    Some(t) if out.is_empty() => out.extend(rows(t, RowKind::Result)),
                    Some(_) => {}
                    None if out.is_empty() => {
                        let types: Vec<&str> = data.keys().map(String::as_str).collect();
                        out.push(Row {
                            text: format!("[{}]", types.join(", ")),
                            kind: RowKind::Media,
                        });
                    }
                    None => {}
                }
                out
            }
            Output::Error {
                ename,
                evalue,
                traceback,
            } => {
                let text = if traceback.is_empty() {
                    format!("{ename}: {evalue}")
                } else {
                    traceback.join("\n")
                };
                rows(&strip_ansi(&text), RowKind::Error)
            }
        }
    }

    /// The picture it shows, if any: MIME type and size in pixels (PNG
    /// and JPEG sizes are read from the picture).
    pub fn image(&self) -> Option<(&str, Option<(u32, u32)>)> {
        let Output::Data { data, .. } = self else {
            return None;
        };
        for mime in ["image/png", "image/jpeg", "image/gif", "image/svg+xml"] {
            if data.contains_key(mime) {
                let size = self.image_bytes(mime).and_then(|b| image_size(&b));
                return Some((mime, size));
            }
        }
        None
    }

    /// The widget it shows, by its id.
    pub fn widget(&self) -> Option<&str> {
        let Output::Data { data, .. } = self else {
            return None;
        };
        data.get("application/vnd.jupyter.widget-view+json")?["model_id"].as_str()
    }

    /// What it shows as `mime`, when that is text.
    pub fn text_of(&self, mime: &str) -> Option<&str> {
        let Output::Data { data, .. } = self else {
            return None;
        };
        data.get(mime)?.as_str()
    }

    /// What it shows as `mime`, when that is JSON.
    pub fn json_of(&self, mime: &str) -> Option<&Value> {
        let Output::Data { data, .. } = self else {
            return None;
        };
        data.get(mime)
    }

    /// The bytes of a picture of type `mime` (base64 decoded; SVG as is).
    pub fn image_bytes(&self, mime: &str) -> Option<Vec<u8>> {
        let Output::Data { data, .. } = self else {
            return None;
        };
        let s = data.get(mime)?.as_str()?;
        if mime == "image/svg+xml" {
            return Some(s.as_bytes().to_vec());
        }
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(clean).ok()
    }
}

/// Appends `new` to `outputs`, merging text into the stream before it
/// when it is the same stream (as Jupyter shows it).
pub fn push(outputs: &mut Vec<Output>, new: Output) {
    if let (
        Some(Output::Stream { name, text }),
        Output::Stream {
            name: new_name,
            text: new_text,
        },
    ) = (outputs.last_mut(), &new)
    {
        if name == new_name {
            text.push_str(new_text);
            return;
        }
    }
    outputs.push(new);
}

fn str_of(v: Option<&Value>) -> String {
    v.map(join_text).unwrap_or_default()
}

fn is_text_type(mime: &str) -> bool {
    mime.starts_with("text/") || mime == "image/svg+xml"
}

/// A MIME bundle with its multiline strings joined.
fn joined_bundle(v: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(o) = v.as_object() {
        for (k, v) in o {
            let v = match v {
                Value::Array(_) if is_text_type(k) || k.starts_with("image/") => {
                    Value::String(join_text(v))
                }
                v => v.clone(),
            };
            out.insert(k.clone(), v);
        }
    }
    out
}

/// Takes out the ANSI escape sequences (the colours of tracebacks).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                // parameters, then one final byte in @..~
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                // OSC: up to BEL or ST
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

/// The lines of text as a terminal leaves them: a carriage return starts
/// the line again (progress bars), escape sequences are dropped.
pub fn terminal_lines(text: &str) -> Vec<String> {
    strip_ansi(text)
        .split('\n')
        .map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            l.rsplit('\r').next().unwrap_or(l).to_string()
        })
        .collect()
}

/// Width and height of a PNG, JPEG or GIF.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.len() >= 24 {
        let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
        return Some((w, h));
    }
    if b.starts_with(b"GIF8") && b.len() >= 10 {
        return Some((
            u16::from_le_bytes([b[6], b[7]]) as u32,
            u16::from_le_bytes([b[8], b[9]]) as u32,
        ));
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                return None;
            }
            let marker = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            // SOF0..SOF15 but DHT, JPG and DAC
            if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_round_trip() {
        let v = json!({"name": "stdout", "output_type": "stream", "text": ["a\n", "b\n"]});
        let o = Output::from_json(&v).unwrap();
        assert_eq!(
            o,
            Output::Stream {
                name: "stdout".into(),
                text: "a\nb\n".into()
            }
        );
        assert_eq!(o.to_json(), v);
        assert_eq!(
            o.rows().iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn merges_streams() {
        let mut v = Vec::new();
        push(
            &mut v,
            Output::Stream {
                name: "stdout".into(),
                text: "a".into(),
            },
        );
        push(
            &mut v,
            Output::Stream {
                name: "stdout".into(),
                text: "b".into(),
            },
        );
        push(
            &mut v,
            Output::Stream {
                name: "stderr".into(),
                text: "c".into(),
            },
        );
        assert_eq!(v.len(), 2);
    }

    #[test]
    fn error_rows_without_colours() {
        let o = Output::from_message(
            "error",
            &json!({"ename": "NameError", "evalue": "x", "traceback": ["\u{1b}[0;31mNameError\u{1b}[0m: x"]}),
        )
        .unwrap();
        assert_eq!(o.rows()[0].text, "NameError: x");
        assert_eq!(o.rows()[0].kind, RowKind::Error);
    }

    #[test]
    fn png_picture() {
        // a 1x1 PNG
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let o = Output::from_message(
            "display_data",
            &json!({"data": {"image/png": png, "text/plain": "<Figure>"}, "metadata": {}}),
        )
        .unwrap();
        assert_eq!(o.image(), Some(("image/png", Some((1, 1)))));
        let rows = o.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, RowKind::Media);
    }

    #[test]
    fn carriage_returns() {
        assert_eq!(terminal_lines("10%\r50%\r100%\nok"), ["100%", "ok"]);
    }
}
