//! Changes to a PDF file, written the way the format has it: what is new
//! goes after the end of the file (an "incremental update", ISO 32000-1,
//! 7.5.6), and every byte that was there stays. Undo takes the end off
//! again, and a signature still covers what was signed.
//!
//! What is added is ASCII only, so that it can be appended to the text the
//! document holds the file as, whatever its encoding.

use hayro::hayro_syntax::object::{
    Array, Dict, FromBytes, MaybeRef, Name, ObjRef, Object, ObjectIdentifier,
};
use hayro::hayro_syntax::Pdf;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// A PDF object that can be changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    /// A number, name, string, reference..., as it is written.
    Raw(String),
    Array(Vec<Val>),
    /// The keys are names as they are written, without their slash.
    Dict(Vec<(String, Val)>),
}

/// The bytes of a name, written.
pub fn name(b: &[u8]) -> String {
    let mut out = String::new();
    for &c in b {
        if c.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&c) {
            out.push(c as char);
        } else {
            let _ = write!(out, "#{c:02X}");
        }
    }
    out
}

/// The bytes of a string, written.
pub fn string(b: &[u8]) -> String {
    if b.iter().any(|c| !(b' '..=b'~').contains(c)) {
        let mut out = String::from("<");
        for c in b {
            let _ = write!(out, "{c:02X}");
        }
        out.push('>');
        return out;
    }
    let mut out = String::from("(");
    for &c in b {
        if b"()\\".contains(&c) {
            out.push('\\');
        }
        out.push(c as char);
    }
    out.push(')');
    out
}

/// A text string: ASCII as it is, anything else in UTF-16.
pub fn text(s: &str) -> Val {
    if s.bytes().all(|c| (b' '..=b'~').contains(&c)) {
        return Val::Raw(string(s.as_bytes()));
    }
    let mut b = vec![0xFE, 0xFF];
    for u in s.encode_utf16() {
        b.extend(u.to_be_bytes());
    }
    Val::Raw(string(&b))
}

/// A number, short.
pub fn num(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s {
        "" | "-0" => "0".into(),
        s => s.into(),
    }
}

pub fn nums(v: &[f64]) -> Val {
    Val::Array(v.iter().map(|n| Val::Raw(num(*n))).collect())
}

pub fn reference(id: ObjectIdentifier) -> Val {
    Val::Raw(format!("{} {} R", id.obj_number, id.gen_number))
}

impl Val {
    pub fn raw(s: impl Into<String>) -> Val {
        Val::Raw(s.into())
    }

    /// `/Name`.
    pub fn name(s: &[u8]) -> Val {
        Val::Raw(format!("/{}", name(s)))
    }

    pub fn dict<const N: usize>(entries: [(&str, Val); N]) -> Val {
        Val::Dict(entries.map(|(k, v)| (k.to_string(), v)).into())
    }

    pub fn from_object(o: &Object<'_>) -> Val {
        match o {
            Object::Null(_) => Val::raw("null"),
            Object::Boolean(b) => Val::raw(b.to_string()),
            Object::Number(n) => {
                // a whole number stays one: some keys take nothing else
                let v = n.as_f64();
                match v.fract() == 0.0 && v.abs() < 1e15 {
                    true => Val::raw(format!("{}", v as i64)),
                    false => Val::raw(format!("{v:.6}").trim_end_matches('0').to_string()),
                }
            }
            Object::String(s) => Val::raw(string(s.as_bytes())),
            Object::Name(n) => Val::name(n.as_ref()),
            Object::Dict(d) => Val::from_dict(d),
            Object::Array(a) => Val::from_array(a),
            // a stream is always an object of its own
            Object::Stream(_) => Val::raw("null"),
        }
    }

    fn from_ref(o: &MaybeRef<Object<'_>>) -> Val {
        match o {
            MaybeRef::Ref(r) => reference((*r).into()),
            MaybeRef::NotRef(o) => Val::from_object(o),
        }
    }

    pub fn from_dict(d: &Dict<'_>) -> Val {
        Val::Dict(
            d.entries()
                .map(|(k, v)| (name(k.as_ref()), Val::from_ref(&v)))
                .collect(),
        )
    }

    pub fn from_array(a: &Array<'_>) -> Val {
        Val::Array(a.raw_iter().map(|v| Val::from_ref(&v)).collect())
    }

    pub fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Dict(d) => d.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The object this is a reference to.
    pub fn target(&self) -> Option<ObjectIdentifier> {
        let Val::Raw(s) = self else {
            return None;
        };
        let mut parts = s.split(' ');
        let id = ObjectIdentifier::new(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        (parts.next() == Some("R") && parts.next().is_none()).then_some(id)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Val> {
        match self {
            Val::Dict(d) => d.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn set(&mut self, key: &str, value: Val) {
        if let Some(v) = self.get_mut(key) {
            *v = value;
        } else if let Val::Dict(d) = self {
            d.push((key.to_string(), value));
        }
    }

    pub fn remove(&mut self, key: &str) {
        if let Val::Dict(d) = self {
            d.retain(|(k, _)| k != key);
        }
    }

    /// Puts what `f` gives in the place of each reference within.
    pub fn each_reference(&mut self, f: &mut impl FnMut(ObjectIdentifier) -> Val) {
        match self {
            Val::Raw(_) => {
                if let Some(id) = self.target() {
                    *self = f(id);
                }
            }
            Val::Array(a) => a.iter_mut().for_each(|v| v.each_reference(f)),
            Val::Dict(d) => d.iter_mut().for_each(|(_, v)| v.each_reference(f)),
        }
    }

    pub fn write(&self, out: &mut String) {
        match self {
            Val::Raw(s) => out.push_str(s),
            Val::Array(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            Val::Dict(d) => {
                out.push_str("<<");
                for (k, v) in d {
                    let _ = write!(out, " /{k} ");
                    v.write(out);
                }
                out.push_str(" >>");
            }
        }
    }
}

/// `data` in ASCII85, with its end.
pub fn ascii85(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() / 4 * 5 + data.len() / 60 + 8);
    let mut line = 0;
    for part in data.chunks(4) {
        let mut four = [0; 4];
        four[..part.len()].copy_from_slice(part);
        let mut n = u32::from_be_bytes(four);
        if n == 0 && part.len() == 4 {
            out.push('z');
            line += 1;
        } else {
            let mut five = [0; 5];
            for d in five.iter_mut().rev() {
                *d = b'!' + (n % 85) as u8;
                n /= 85;
            }
            // (a line that starts with "%" is a comment to some programs, but
            // not within a stream)
            out.extend(five[..=part.len()].iter().map(|b| *b as char));
            line += 5;
        }
        if line >= 100 {
            out.push('\n');
            line = 0;
        }
    }
    out.push_str("~>");
    out
}

/// The section at the end of the file, which leads to all the others.
struct Tail {
    startxref: usize,
    /// The file has cross-reference streams, not tables: then the new
    /// section is one too.
    stream: bool,
    size: u32,
    info: Option<ObjRef>,
    id: Option<Vec<u8>>,
}

fn find_last(data: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::rfind(data, needle)
}

fn tail(data: &[u8]) -> Result<Tail, String> {
    let damaged = || "the file is damaged".to_string();
    let at = find_last(data, b"startxref").ok_or_else(damaged)?;
    let startxref: usize = data[at + 9..]
        .iter()
        .copied()
        .skip_while(|c| c.is_ascii_whitespace())
        .take_while(u8::is_ascii_digit)
        .fold(String::new(), |mut s, c| {
            s.push(c as char);
            s
        })
        .parse()
        .map_err(|_| damaged())?;
    // the trailer may be somewhere else than it says: the last one then
    let section = data.get(startxref..).unwrap_or_default();
    let blank = section
        .iter()
        .take_while(|c| c.is_ascii_whitespace())
        .count();
    let section = &section[blank..];
    let stream = section.first().is_some_and(u8::is_ascii_digit);
    let from = if stream {
        memchr::memmem::find(section, b"<<").map(|p| &section[p..])
    } else {
        memchr::memmem::find(section, b"trailer")
            .map(|p| &section[p + 7..])
            .or_else(|| find_last(data, b"trailer").map(|p| &data[p + 7..]))
    }
    .ok_or_else(damaged)?;
    let blank = from.iter().take_while(|c| c.is_ascii_whitespace()).count();
    let dict = Dict::from_bytes(&from[blank..]).ok_or_else(damaged)?;
    if dict.contains_key("Encrypt") {
        return Err("it is encrypted".into());
    }
    let id = dict
        .get::<Array<'_>>("ID")
        .and_then(|a| {
            a.flex_iter()
                .next::<hayro::hayro_syntax::object::String<'_>>()
        })
        .map(|s| s.as_bytes().to_vec());
    // numbers in use, should the trailer say too few
    let mut size = dict.get::<u32>("Size").unwrap_or(1).max(1);
    for p in memchr::memmem::find_iter(data, b" obj") {
        let head = &data[p.saturating_sub(17)..p];
        let mut parts = head.rsplit(|c| !c.is_ascii_digit());
        let generation = parts.next().is_some_and(|g| !g.is_empty());
        let number = parts
            .next()
            .and_then(|n| std::str::from_utf8(n).ok()?.parse::<u32>().ok());
        if let (true, Some(n)) = (generation, number) {
            // (the largest number a PDF may have)
            if n < 8_388_607 {
                size = size.max(n + 1);
            }
        }
    }
    Ok(Tail {
        startxref,
        stream,
        size,
        info: dict.get_ref("Info"),
        id,
    })
}

struct Body {
    generation: i32,
    val: Val,
    stream: Option<String>,
}

/// Objects to be added to a PDF file or to take the place of others in it.
pub struct Update<'a> {
    pub pdf: &'a Pdf,
    tail: Tail,
    next: u32,
    objects: BTreeMap<u32, Body>,
}

impl<'a> Update<'a> {
    /// Fails for a file that cannot be changed.
    pub fn new(pdf: &'a Pdf) -> Result<Self, String> {
        let tail = tail(pdf.data().as_ref())?;
        Ok(Update {
            pdf,
            next: tail.size,
            tail,
            objects: BTreeMap::new(),
        })
    }

    fn put(&mut self, val: Val, stream: Option<String>) -> ObjectIdentifier {
        let id = ObjectIdentifier::new(self.next, 0);
        self.next += 1;
        self.objects.insert(
            id.obj_number,
            Body {
                generation: 0,
                val,
                stream,
            },
        );
        id
    }

    pub fn add(&mut self, val: Val) -> ObjectIdentifier {
        self.put(val, None)
    }

    /// A stream of ASCII `content`; `dict` gets its length.
    pub fn add_stream(&mut self, mut dict: Val, content: String) -> ObjectIdentifier {
        dict.set("Length", Val::raw(content.len().to_string()));
        self.put(dict, Some(content))
    }

    /// A stream of any bytes, packed.
    pub fn add_bytes(&mut self, mut dict: Val, bytes: &[u8]) -> ObjectIdentifier {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6);
        dict.set("Filter", Val::raw("[/ASCII85Decode /FlateDecode]"));
        self.add_stream(dict, ascii85(&packed))
    }

    /// The number of an object that comes later, by [`Update::fill`].
    pub fn reserve(&mut self) -> ObjectIdentifier {
        let id = ObjectIdentifier::new(self.next, 0);
        self.next += 1;
        id
    }

    /// Puts an object where one was reserved. `bytes`: it is a stream, of
    /// those bytes as `val` says they are packed.
    pub fn fill(&mut self, id: ObjectIdentifier, mut val: Val, bytes: Option<&[u8]>) {
        let stream = bytes.map(|bytes| {
            for (key, first) in [("Filter", "/ASCII85Decode"), ("DecodeParms", "null")] {
                let new = match val.get(key).cloned() {
                    Some(Val::Array(mut a)) => {
                        a.insert(0, Val::raw(first));
                        Val::Array(a)
                    }
                    Some(one) => Val::Array(vec![Val::raw(first), one]),
                    None if key == "Filter" => Val::raw(first),
                    None => continue,
                };
                val.set(key, new);
            }
            let content = ascii85(bytes);
            val.set("Length", Val::raw(content.len().to_string()));
            content
        });
        let body = Body {
            generation: 0,
            val,
            stream,
        };
        self.objects.insert(id.obj_number, body);
    }

    /// The object `id`, to be changed.
    pub fn object(&mut self, id: ObjectIdentifier) -> Result<&mut Val, String> {
        if !self.objects.contains_key(&id.obj_number) {
            let val = match self.pdf.xref().get::<Object<'_>>(id) {
                Some(o @ (Object::Dict(_) | Object::Array(_))) => Val::from_object(&o),
                _ => return Err("a part of the file could not be read".into()),
            };
            self.objects.insert(
                id.obj_number,
                Body {
                    generation: id.gen_number,
                    val,
                    stream: None,
                },
            );
        }
        Ok(&mut self.objects.get_mut(&id.obj_number).unwrap().val)
    }

    /// What goes to the end of the file.
    pub fn finish(mut self) -> String {
        let data = self.pdf.data().as_ref();
        let base = data.len();
        let mut out = String::new();
        if !matches!(data.last(), Some(b'\n' | b'\r')) {
            out.push('\n');
        }
        let mut places: Vec<(u32, i32, usize)> = Vec::new();
        for (n, body) in &self.objects {
            places.push((*n, body.generation, base + out.len()));
            let _ = writeln!(out, "{n} {} obj", body.generation);
            body.val.write(&mut out);
            if let Some(s) = &body.stream {
                let _ = write!(out, "\nstream\n{s}\nendstream");
            }
            out.push_str("\nendobj\n");
        }
        let mut trailer = Val::Dict(Vec::new());
        trailer.set("Root", reference(self.pdf.xref().root_id()));
        if let Some(info) = self.tail.info {
            trailer.set("Info", reference(info.into()));
        }
        if let Some(id) = &self.tail.id {
            // the second half tells versions of a file apart
            use std::hash::{Hash as _, Hasher as _};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (base, &out).hash(&mut h);
            let now = format!("{:016X}", h.finish());
            trailer.set(
                "ID",
                Val::Array(vec![Val::raw(string(id)), Val::raw(string(now.as_bytes()))]),
            );
        }
        trailer.set("Prev", Val::raw(self.tail.startxref.to_string()));
        let start = base + out.len();
        if self.tail.stream {
            places.push((self.next, 0, start));
            self.next += 1;
        }
        // runs of numbers that follow each other
        let mut runs: Vec<&[(u32, i32, usize)]> = Vec::new();
        let mut from = 0;
        for i in 1..=places.len() {
            if i == places.len() || places[i].0 != places[i - 1].0 + 1 {
                runs.push(&places[from..i]);
                from = i;
            }
        }
        trailer.set("Size", Val::raw(self.next.to_string()));
        if self.tail.stream {
            let mut index = Vec::new();
            let mut hex = String::new();
            for run in &runs {
                index.push(Val::raw(run[0].0.to_string()));
                index.push(Val::raw(run.len().to_string()));
                for (_, generation, at) in run.iter() {
                    let _ = write!(hex, "01{:08X}{:04X}", *at as u32, *generation as u16);
                }
            }
            hex.push('>');
            trailer.set("Type", Val::raw("/XRef"));
            trailer.set("W", Val::raw("[1 4 2]"));
            trailer.set("Index", Val::Array(index));
            trailer.set("Filter", Val::raw("/ASCIIHexDecode"));
            trailer.set("Length", Val::raw(hex.len().to_string()));
            let _ = writeln!(out, "{} 0 obj", self.next - 1);
            trailer.write(&mut out);
            let _ = write!(out, "\nstream\n{hex}\nendstream\nendobj\n");
        } else {
            // (some readers want the entry of object 0 in every table)
            out.push_str("xref\n0 1\n0000000000 65535 f \n");
            for run in &runs {
                let _ = writeln!(out, "{} {}", run[0].0, run.len());
                for (_, generation, at) in run.iter() {
                    let _ = writeln!(out, "{at:010} {generation:05} n ");
                }
            }
            out.push_str("trailer\n");
            trailer.write(&mut out);
            out.push('\n');
        }
        let _ = write!(out, "startxref\n{start}\n%%EOF\n");
        out
    }
}

/// `/Key` of `d` as text.
pub fn name_of(d: &Dict<'_>, key: &str) -> Option<String> {
    d.get::<Name<'_>>(key).map(|n| n.as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_values() {
        assert_eq!(string(b"a(b)\\"), "(a\\(b\\)\\\\)");
        assert_eq!(string(b"\x01z"), "<017A>");
        assert_eq!(name(b"A B#"), "A#20B#23");
        assert_eq!(text("Hi"), Val::raw("(Hi)"));
        assert_eq!(text("č"), Val::raw("<FEFF010D>"));
        assert_eq!(num(1.0), "1");
        assert_eq!(num(-0.0001), "0");
        assert_eq!(num(0.25), "0.25");
        assert_eq!(num(100.0), "100");
        assert_eq!(ascii85(b"Man \0\0\0\0s"), "9jqo^zEr~>");
        assert_eq!(
            Val::raw("12 0 R").target(),
            Some(ObjectIdentifier::new(12, 0))
        );
        assert_eq!(Val::raw("12").target(), None);
        let d = Dict::from_bytes(b"<< /A [1 2.5 (x) 3 0 R] /B << /C /D#20E >> /N true >>").unwrap();
        let mut out = String::new();
        Val::from_dict(&d).write(&mut out);
        assert_eq!(out, "<< /A [1 2.5 (x) 3 0 R] /B << /C /D#20E >> /N true >>");
    }
}
