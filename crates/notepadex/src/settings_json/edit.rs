//! Changes one value in the text of a `settings.json` and leaves the rest
//! of it, comments and layout included, as it was written.

use serde_json::Value;

/// A member of an object: its key, and where its value is in the text.
struct Member {
    key: String,
    /// Where the key starts.
    name: usize,
    value: std::ops::Range<usize>,
}

/// An object in the text: where its `{` and `}` are, and its members.
struct Object {
    open: usize,
    close: usize,
    members: Vec<Member>,
}

struct Scanner<'a> {
    b: &'a [u8],
    i: usize,
}

const BROKEN: &str = "the file is not valid JSON";

impl Scanner<'_> {
    /// Past white space, comments and (between members) commas.
    fn blank(&mut self, commas: bool) {
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b'/' if self.b.get(self.i + 1) == Some(&b'/') => {
                    while self.b.get(self.i).is_some_and(|c| *c != b'\n') {
                        self.i += 1;
                    }
                }
                b'/' if self.b.get(self.i + 1) == Some(&b'*') => {
                    self.i += 2;
                    while self.i < self.b.len() && !self.b[self.i..].starts_with(b"*/") {
                        self.i += 1;
                    }
                    self.i += 2;
                }
                b',' if commas => self.i += 1,
                c if c.is_ascii_whitespace() => self.i += 1,
                // the byte order mark
                0xEF | 0xBB | 0xBF => self.i += 1,
                _ => break,
            }
        }
    }

    fn string(&mut self) -> Result<(), String> {
        if self.b.get(self.i) != Some(&b'"') {
            return Err(BROKEN.into());
        }
        self.i += 1;
        loop {
            match self.b.get(self.i) {
                None => return Err(BROKEN.into()),
                Some(b'\\') => self.i += 2,
                Some(b'"') => {
                    self.i += 1;
                    return Ok(());
                }
                Some(_) => self.i += 1,
            }
        }
    }

    /// Past one value.
    fn value(&mut self) -> Result<(), String> {
        match self.b.get(self.i) {
            Some(b'"') => self.string(),
            Some(b'{' | b'[') => {
                let mut depth = 0usize;
                loop {
                    self.blank(true);
                    match self.b.get(self.i) {
                        None => return Err(BROKEN.into()),
                        Some(b'"') => self.string()?,
                        Some(c) => {
                            match c {
                                b'{' | b'[' => depth += 1,
                                b'}' | b']' => depth -= 1,
                                _ => {}
                            }
                            self.i += 1;
                            if depth == 0 {
                                return Ok(());
                            }
                        }
                    }
                }
            }
            Some(_) => {
                let from = self.i;
                while self
                    .b
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c))
                {
                    self.i += 1;
                }
                if self.i == from {
                    return Err(BROKEN.into());
                }
                Ok(())
            }
            None => Err(BROKEN.into()),
        }
    }
}

/// The object whose `{` is at or after `from` (behind blanks only).
fn object(text: &str, from: usize) -> Result<Object, String> {
    let mut s = Scanner {
        b: text.as_bytes(),
        i: from,
    };
    s.blank(false);
    if s.b.get(s.i) != Some(&b'{') {
        return Err("the settings must be an object".into());
    }
    let open = s.i;
    s.i += 1;
    let mut members = Vec::new();
    loop {
        s.blank(true);
        if s.b.get(s.i) == Some(&b'}') {
            return Ok(Object {
                open,
                close: s.i,
                members,
            });
        }
        let k = s.i;
        s.string()?;
        let key: String = serde_json::from_str(&text[k..s.i]).map_err(|e| e.to_string())?;
        s.blank(false);
        if s.b.get(s.i) != Some(&b':') {
            return Err(BROKEN.into());
        }
        s.i += 1;
        s.blank(false);
        let v = s.i;
        s.value()?;
        members.push(Member {
            key,
            name: k,
            value: v..s.i,
        });
    }
}

/// `value` as text, its lines after the first indented by `indent`.
fn written(value: &Value, indent: &str) -> String {
    // short lists of plain values stay on one line
    if let Value::Array(a) = value {
        let plain = a.iter().all(|v| !v.is_array() && !v.is_object());
        let line = a.iter().map(Value::to_string).collect::<Vec<_>>();
        if plain && line.iter().map(String::len).sum::<usize>() < 72 {
            return format!("[{}]", line.join(", "));
        }
    }
    serde_json::to_string_pretty(value)
        .unwrap_or_default()
        .replace('\n', &format!("\n{indent}"))
}

/// The white space the line of `at` starts with.
fn indent_at(text: &str, at: usize) -> &str {
    let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let rest = &text[line..];
    &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}

/// `text` with the setting at `path` (`["terminal", "restore"]`) set to
/// `value`. Objects on the way that are missing are made. An empty file is
/// an empty object.
pub fn set(text: &str, path: &[&str], value: &Value) -> Result<String, String> {
    let base = if crate::tasks::strip_jsonc(text).trim().is_empty() {
        let newline = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        format!("{text}{newline}{{\n}}\n")
    } else {
        text.to_string()
    };
    let out = place(&base, path, value)?;
    // never leave a file that says something else than it should
    let read: Value =
        serde_json::from_str(crate::tasks::strip_jsonc(&out).trim_start_matches('\u{feff}'))
            .map_err(|_| BROKEN.to_string())?;
    let found = path.iter().try_fold(&read, |v, k| v.get(k));
    if found != Some(value) {
        return Err(format!("\"{}\" could not be set", path.join(".")));
    }
    Ok(out)
}

fn place(text: &str, path: &[&str], value: &Value) -> Result<String, String> {
    let mut obj = object(text, 0)?;
    for (depth, key) in path.iter().enumerate() {
        let last = depth + 1 == path.len();
        // the last one counts when a key is there twice, as for serde
        let member = obj.members.iter().rev().find(|m| m.key == *key);
        match member {
            Some(m) if last => {
                let new = written(value, indent_at(text, m.value.start));
                return Ok(format!(
                    "{}{new}{}",
                    &text[..m.value.start],
                    &text[m.value.end..]
                ));
            }
            // an object, or something else in its place (null)
            Some(m) if text[m.value.clone()].starts_with('{') => {
                obj = object(text, m.value.start)?;
            }
            Some(m) => {
                let inner = nested(&path[depth + 1..], value);
                let new = written(&inner, indent_at(text, m.value.start));
                return Ok(format!(
                    "{}{new}{}",
                    &text[..m.value.start],
                    &text[m.value.end..]
                ));
            }
            None => return Ok(insert(text, &obj, key, &nested(&path[depth + 1..], value))),
        }
    }
    Err("no setting was named".into())
}

/// `text` without the setting at `path`. The comment lines above it stay.
pub fn remove(text: &str, path: &[&str]) -> Result<String, String> {
    let mut out = text.to_string();
    // it can be there twice
    while let Some(next) = without(&out, path)? {
        out = next;
    }
    Ok(out)
}

fn without(text: &str, path: &[&str]) -> Result<Option<String>, String> {
    let mut obj = object(text, 0)?;
    let Some((last, way)) = path.split_last() else {
        return Ok(None);
    };
    for key in way {
        match obj.members.iter().rev().find(|m| m.key == *key) {
            Some(m) if text[m.value.clone()].starts_with('{') => {
                obj = object(text, m.value.start)?;
            }
            _ => return Ok(None),
        }
    }
    let Some(i) = obj.members.iter().position(|m| m.key == *last) else {
        return Ok(None);
    };
    let m = &obj.members[i];
    let mut s = Scanner {
        b: text.as_bytes(),
        i: m.value.end,
    };
    s.blank(false);
    // of the last one the comma before it stays, as a trailing comma
    let (mut from, mut to) = (m.name, m.value.end);
    if s.b.get(s.i) == Some(&b',') {
        to = s.i + 1;
    }
    // its line, when it has one of its own
    let line = text[..from].rfind('\n').map_or(0, |i| i + 1);
    if text[line..from].trim().is_empty() {
        let rest = &text[to..];
        let end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let beside = rest[..end].trim();
        if beside.is_empty() || beside.starts_with("//") {
            (from, to) = (line, to + end);
        }
    }
    Ok(Some(format!("{}{}", &text[..from], &text[to..])))
}

fn nested(path: &[&str], value: &Value) -> Value {
    path.iter().rev().fold(value.clone(), |v, k| {
        Value::Object([(k.to_string(), v)].into_iter().collect())
    })
}

/// Puts a new member last in `obj`.
fn insert(text: &str, obj: &Object, key: &str, value: &Value) -> String {
    let outer = indent_at(text, obj.open).to_string();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let one_line = !text[obj.open..obj.close].contains('\n');
    let indent = match obj.members.first() {
        Some(m) if !one_line => indent_at(text, m.value.start).to_string(),
        _ => format!("{outer}  "),
    };
    let name = Value::String(key.to_string());
    let new = format!("{name}: {}", written(value, &indent).replace('\n', newline));
    let Some(m) = obj.members.last() else {
        // before what else is there: only comments
        let rest = &text[obj.open + 1..];
        let end = if one_line {
            format!("{newline}{outer}")
        } else {
            String::new()
        };
        return format!("{}{newline}{indent}{new}{end}{rest}", &text[..=obj.open]);
    };
    // after the last member, its comma and the comment beside it
    let after = &text[m.value.end..obj.close];
    let mut s = Scanner {
        b: after.as_bytes(),
        i: 0,
    };
    s.blank(false);
    let comma = after.as_bytes().get(s.i) == Some(&b',');
    let (at, comma_text) = if comma {
        (m.value.end + s.i + 1, "")
    } else {
        (m.value.end, ",")
    };
    if one_line {
        return format!("{}{comma_text} {new}{}", &text[..at], &text[at..]);
    }
    let rest_of_line = text[at..obj.close].split('\n').next().unwrap_or("");
    let beside = rest_of_line.trim();
    let line = if beside.is_empty() || beside.starts_with("//") {
        rest_of_line.trim_end().len()
    } else {
        0
    };
    format!(
        "{}{comma_text}{}{newline}{indent}{new}{}",
        &text[..at],
        &text[at..at + line],
        &text[at + line..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_value_is_replaced_in_place() {
        let text =
            "// mine\n{\n  \"tab_size\": 4, // columns\n  \"view\": { \"minimap\": true }\n}\n";
        assert_eq!(
            set(text, &["tab_size"], &json!(2)).unwrap(),
            text.replace("4,", "2,")
        );
        assert_eq!(
            set(text, &["view", "minimap"], &json!(false)).unwrap(),
            text.replace("true", "false")
        );
    }

    #[test]
    fn a_new_value_goes_last() {
        assert_eq!(
            set("{\n  \"a\": 1 // one\n}\n", &["b"], &json!("x")).unwrap(),
            "{\n  \"a\": 1, // one\n  \"b\": \"x\"\n}\n"
        );
        // a trailing comma, and a commented setting behind it
        assert_eq!(
            set("{\n\t\"a\": 1,\n\t// \"c\": 2\n}", &["b"], &json!(true)).unwrap(),
            "{\n\t\"a\": 1,\n\t\"b\": true\n\t// \"c\": 2\n}"
        );
        assert_eq!(
            set("{ \"a\": { \"x\": 1 } }", &["a", "y"], &json!([1, 2])).unwrap(),
            "{ \"a\": { \"x\": 1, \"y\": [1, 2] } }"
        );
    }

    #[test]
    fn missing_objects_are_made() {
        assert_eq!(
            set("", &["view", "minimap"], &json!(true)).unwrap(),
            "{\n  \"view\": {\n    \"minimap\": true\n  }\n}\n"
        );
        assert_eq!(
            set("{\r\n  // none\r\n}", &["a"], &json!(1)).unwrap(),
            "{\r\n  \"a\": 1\r\n  // none\r\n}"
        );
        assert_eq!(
            set("{\"a\": null}", &["a", "b"], &json!(1)).unwrap(),
            "{\"a\": {\n  \"b\": 1\n}}"
        );
        assert_eq!(set("{}", &["a"], &json!(1)).unwrap(), "{\n  \"a\": 1\n}");
    }

    #[test]
    fn strings_and_comments_hold_no_braces() {
        let text = "{\n  \"a\": \"} // \\\" {\", /* } */\n  \"b\": [ \"]\", 1 ]\n}";
        let out = set(text, &["c"], &json!(3)).unwrap();
        assert!(out.starts_with(&text[..text.len() - 2]));
        assert!(out.ends_with(",\n  \"c\": 3\n}"), "{out}");
    }

    #[test]
    fn a_setting_is_taken_out() {
        let text =
            "{\n  \"a\": 1,\n  // two\n  \"b\": { \"x\": 1, \"y\": 2 }, // b\n  \"c\": 3\n}\n";
        assert_eq!(
            remove(text, &["b"]).unwrap(),
            "{\n  \"a\": 1,\n  // two\n  \"c\": 3\n}\n"
        );
        assert_eq!(
            remove(text, &["b", "x"]).unwrap(),
            text.replace("{ \"x\": 1, ", "{  ")
        );
        assert_eq!(
            remove(text, &["c"]).unwrap(),
            text.replace("  \"c\": 3\n", "")
        );
        assert_eq!(remove(text, &["d"]).unwrap(), text);
        assert_eq!(remove("{\"a\": 1, \"a\": 2}", &["a"]).unwrap(), "{ }");
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        assert!(set("{ \"a\": ", &["a"], &json!(1)).is_err());
        assert!(set("[1]", &["a"], &json!(1)).is_err());
        assert!(set("{ \"a\" 1 }", &["b"], &json!(1)).is_err());
    }

    #[test]
    fn the_template_takes_every_setting() {
        let mut text = super::super::TEMPLATE.to_string();
        for (path, v) in [
            (vec!["tab_size"], json!(2)),
            (vec!["view", "minimap"], json!(true)),
            (vec!["languages", "Python", "tab_size"], json!(4)),
            (vec!["view", "breadcrumbs"], json!(false)),
        ] {
            text = set(&text, &path, &v).unwrap();
        }
        assert!(super::super::parse(&text).is_ok(), "{text}");
        assert!(text.contains("// \"hard_tabs\": false"));
    }
}
