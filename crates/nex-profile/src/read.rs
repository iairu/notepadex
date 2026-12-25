//! Reads the profiles that profilers write.

use crate::paths::from_url;
use crate::profile::{Clock, Raw, RawFrame};
use crate::sourcemap::Map;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;

/// Reads a file somebody chose: a `.cpuprofile` of V8 (Node.js, Chrome),
/// a profile of Go (`pprof`), the text of `perf script`, or stacks as
/// `flamegraph.pl` takes them.
pub fn open(path: &Path) -> Result<Raw, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let raw = guess(&bytes)?;
    if raw.is_empty() {
        return Err("no samples are in it".into());
    }
    Ok(raw)
}

fn guess(bytes: &[u8]) -> Result<Raw, String> {
    if bytes.starts_with(&[0x1F, 0x8B]) {
        return pprof(bytes);
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return pprof(bytes).map_err(|_| UNKNOWN.to_string());
    };
    let start = text.trim_start();
    if start.starts_with('{') {
        return cpuprofile(text)
            .or_else(|_| crate::own::read(text))
            .map_err(|_| UNKNOWN.to_string());
    }
    if text.contains("jdk.ExecutionSample") {
        return Ok(jfr(text));
    }
    if let Ok(raw) = folded(text) {
        return Ok(raw);
    }
    let raw = crate::native::perf::read(text);
    if raw.is_empty() {
        return Err(UNKNOWN.into());
    }
    Ok(raw)
}

const UNKNOWN: &str = "it is no profile of Node.js, Chrome, Go or perf";

// ---- V8 ----------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CallFrame {
    function_name: String,
    #[serde(default)]
    script_id: serde_json::Value,
    url: String,
    line_number: i64,
    #[serde(default)]
    column_number: i64,
}

#[derive(Deserialize)]
struct Tick {
    line: u32,
    ticks: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct V8Node {
    id: u64,
    call_frame: CallFrame,
    #[serde(default)]
    hit_count: u64,
    #[serde(default)]
    children: Vec<u64>,
    #[serde(default)]
    position_ticks: Vec<Tick>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct V8 {
    nodes: Vec<V8Node>,
    #[serde(default)]
    start_time: f64,
    #[serde(default)]
    end_time: f64,
    #[serde(default)]
    samples: Vec<u64>,
    #[serde(default)]
    time_deltas: Vec<f64>,
    /// What our script adds: the source maps of the scripts.
    #[serde(default)]
    source_maps: HashMap<String, String>,
}

/// The name shown for a function without one.
fn js_name(name: &str) -> &str {
    if name.is_empty() {
        "(anonymous)"
    } else {
        name
    }
}

pub fn cpuprofile(text: &str) -> Result<Raw, String> {
    let v: V8 = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut raw = Raw::new(Clock::Cpu);
    let index: HashMap<u64, usize> = v.nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    let mut parent: Vec<Option<usize>> = vec![None; v.nodes.len()];
    for (i, n) in v.nodes.iter().enumerate() {
        for c in n.children.iter().filter_map(|c| index.get(c)) {
            parent[*c] = Some(i);
        }
    }
    // the time from a sample to the next is that of the sample
    let mut seconds = vec![0.0; v.nodes.len()];
    let timed = v.time_deltas.len() == v.samples.len() && !v.samples.is_empty();
    if timed {
        let mut time = v.start_time;
        let mut last: Option<(usize, f64)> = None;
        for (id, delta) in v.samples.iter().zip(&v.time_deltas) {
            time += delta;
            if let Some((i, since)) = last {
                seconds[i] += (time - since).max(0.0) / 1e6;
            }
            last = index.get(id).map(|i| (*i, time));
        }
        if let Some((i, since)) = last {
            seconds[i] += (v.end_time - since).max(0.0) / 1e6;
        }
    } else {
        let hits: u64 = v.nodes.iter().map(|n| n.hit_count).sum();
        let each = (v.end_time - v.start_time).max(0.0) / 1e6 / hits.max(1) as f64;
        for (i, n) in v.nodes.iter().enumerate() {
            seconds[i] = n.hit_count as f64 * each;
        }
    }
    let id = |n: &V8Node| match &n.call_frame.script_id {
        serde_json::Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let mut maps: HashMap<String, Option<Map>> = HashMap::new();
    let mut place = |n: &V8Node, line: u32, column: u32| -> (String, u32) {
        let script = id(n);
        let file = from_url(&n.call_frame.url);
        let map = maps.entry(script.clone()).or_insert_with(|| {
            let url = v.source_maps.get(&script)?;
            Map::load(url, &file)
        });
        match map.as_ref().and_then(|m| m.find(line - 1, column)) {
            Some((file, line)) => (file.to_string(), line + 1),
            None => (file, line),
        }
    };
    // the function of each node, and the lines that ran in it
    let mut of: Vec<Option<RawFrame>> = Vec::with_capacity(v.nodes.len());
    let mut lines: Vec<Vec<(RawFrame, u64)>> = Vec::with_capacity(v.nodes.len());
    for n in &v.nodes {
        let c = &n.call_frame;
        if c.function_name == "(root)" {
            of.push(None);
            lines.push(Vec::new());
            continue;
        }
        let start = u32::try_from(c.line_number + 1).unwrap_or(0);
        let (file, start) = match start {
            0 => (from_url(&c.url), 0),
            _ => place(n, start, c.column_number.max(0) as u32),
        };
        let mut name = js_name(&c.function_name).to_string();
        if c.function_name.is_empty() && c.line_number == 0 && c.column_number == 0 {
            name = "(file)".into();
        }
        let frame = RawFrame {
            name,
            file,
            line: 0,
            start,
        };
        let ticks = n.position_ticks.iter().filter(|t| t.line > 0);
        lines.push(
            ticks
                .map(|t| {
                    let (file, line) = place(n, t.line, 0);
                    // a line that was put in from another file
                    let line = if file == frame.file { line } else { 0 };
                    (
                        RawFrame {
                            line,
                            ..frame.clone()
                        },
                        t.ticks,
                    )
                })
                .collect(),
        );
        of.push(Some(frame));
    }
    for (i, n) in v.nodes.iter().enumerate() {
        if seconds[i] <= 0.0 || n.call_frame.function_name == "(idle)" {
            continue;
        }
        let mut stack = Vec::new();
        let mut at = parent[i];
        while let Some(p) = at {
            if stack.len() > v.nodes.len() {
                return Err("its calls go in a circle".into());
            }
            stack.extend(of[p].clone().map(|f| raw.frame(f)));
            at = parent[p];
        }
        stack.reverse();
        let samples = n.hit_count.max(1);
        let ticks: u64 = lines[i].iter().map(|(_, t)| t).sum();
        if ticks == 0 {
            let Some(f) = of[i].clone() else { continue };
            stack.push(raw.frame(f));
            raw.add(stack, seconds[i], samples);
            continue;
        }
        for (f, t) in &lines[i] {
            let mut stack = stack.clone();
            stack.push(raw.frame(f.clone()));
            raw.add(stack, seconds[i] * *t as f64 / ticks as f64, 0);
        }
        raw.samples += samples;
    }
    Ok(raw)
}

// ---- Java --------------------------------------------------------------------

/// Whether a recording is of a program that only runs others: Maven's and
/// Gradle's own.
pub fn is_java_tool(text: &str) -> bool {
    [
        " org.codehaus.plexus.classworlds.launcher.",
        " org.gradle.launcher.",
        " org.gradle.wrapper.",
        " org.jetbrains.kotlin.daemon.",
    ]
    .iter()
    .any(|t| text.contains(t))
}

/// How often the settings `profile` look.
const JFR_SECONDS: f64 = 0.01;

/// The text of `jfr print --events jdk.ExecutionSample`.
pub fn jfr(text: &str) -> Raw {
    let mut raw = Raw::new(Clock::Cpu);
    let mut stack: Option<Vec<u32>> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("stackTrace = [") {
            stack = Some(Vec::new());
            continue;
        }
        let Some(s) = &mut stack else { continue };
        if line == "]" {
            let mut s = std::mem::take(s);
            stack = None;
            s.reverse();
            raw.add(s, JFR_SECONDS, 1);
            continue;
        }
        if line == "..." {
            continue;
        }
        // com.ex.One$Two.name(int, String) line: 5
        let (call, line) = match line.rsplit_once(" line:") {
            Some((c, l)) => (c, l.trim().parse().unwrap_or(0)),
            None => (line, 0),
        };
        let name = call.split('(').next().unwrap_or(call).trim();
        let Some((class, method)) = name.rsplit_once('.') else {
            continue;
        };
        let outer = class.split('$').next().unwrap_or(class);
        let short = class.rsplit('.').next().unwrap_or(class);
        let extension = if outer.ends_with("Kt") { "kt" } else { "java" };
        let source = outer.strip_suffix("Kt").unwrap_or(outer);
        let frame = raw.frame(RawFrame {
            name: format!("{}.{method}", short.replace('$', ".")),
            file: format!("{}.{extension}", source.replace('.', "/")),
            line,
            start: 0,
        });
        s.push(frame);
    }
    raw
}

// ---- stacks as text ----------------------------------------------------------

/// `main;f;g 12` on each line.
fn folded(text: &str) -> Result<Raw, String> {
    let mut raw = Raw::new(Clock::Cpu);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let (stack, n) = line.trim_end().rsplit_once(' ').ok_or(UNKNOWN)?;
        let n: u64 = n.parse().map_err(|_| UNKNOWN)?;
        if stack.starts_with([' ', '\t']) {
            return Err(UNKNOWN.into());
        }
        let frames = stack.split(';').map(|name| {
            raw.frame(RawFrame {
                name: name.trim().to_string(),
                ..Default::default()
            })
        });
        let frames = frames.collect();
        // they do not say how often they looked: `perf record -F 99` and
        // its like are the custom, but a count reads as milliseconds
        raw.add(frames, n as f64 / 1000.0, n);
    }
    Ok(raw)
}

// ---- pprof -------------------------------------------------------------------

/// A field of a protocol buffer message.
enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..70).step_by(7) {
        let (first, rest) = b.split_first()?;
        *b = rest;
        if shift < 64 {
            v |= u64::from(first & 0x7F) << shift;
        }
        if first & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Calls `each` with the fields of a message, by their numbers.
fn fields<'a>(mut b: &'a [u8], mut each: impl FnMut(u64, Field<'a>)) -> Option<()> {
    while !b.is_empty() {
        let key = varint(&mut b)?;
        let field = match key & 7 {
            0 => Field::Number(varint(&mut b)?),
            2 => {
                let n = usize::try_from(varint(&mut b)?).ok()?;
                let (data, rest) = b.split_at_checked(n)?;
                b = rest;
                Field::Bytes(data)
            }
            kind @ (1 | 5) => {
                b = b.get(if kind == 1 { 8 } else { 4 }..)?;
                continue;
            }
            _ => return None,
        };
        each(key >> 3, field);
    }
    Some(())
}

/// Adds numbers, one or packed.
fn push(out: &mut Vec<u64>, f: Field) {
    match f {
        Field::Number(n) => out.push(n),
        Field::Bytes(mut b) => {
            while let Some(n) = varint(&mut b) {
                out.push(n);
            }
        }
    }
}

/// What `go test -cpuprofile` and `runtime/pprof` write.
pub fn pprof(bytes: &[u8]) -> Result<Raw, String> {
    let mut data = Vec::new();
    if bytes.starts_with(&[0x1F, 0x8B]) {
        flate2::read::GzDecoder::new(bytes)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
    } else {
        data.extend_from_slice(bytes);
    }
    let bad = || "it is cut short or no profile".to_string();
    let mut kinds: Vec<(u64, u64)> = Vec::new();
    let mut samples: Vec<(Vec<u64>, Vec<u64>)> = Vec::new();
    // an address: function and line, the innermost first
    let mut locations: HashMap<u64, Vec<(u64, u32)>> = HashMap::new();
    // name, file and first line
    let mut functions: HashMap<u64, (u64, u64, u32)> = HashMap::new();
    let mut strings: Vec<String> = Vec::new();
    let mut ok = true;
    fields(&data, |n, f| {
        let read = match (n, f) {
            (1, Field::Bytes(b)) => {
                let mut kind = (0, 0);
                let r = fields(b, |n, f| match (n, f) {
                    (1, Field::Number(v)) => kind.0 = v,
                    (2, Field::Number(v)) => kind.1 = v,
                    _ => {}
                });
                kinds.push(kind);
                r
            }
            (2, Field::Bytes(b)) => {
                let (mut at, mut values) = (Vec::new(), Vec::new());
                let r = fields(b, |n, f| match n {
                    1 => push(&mut at, f),
                    2 => push(&mut values, f),
                    _ => {}
                });
                samples.push((at, values));
                r
            }
            (4, Field::Bytes(b)) => {
                let (mut id, mut lines) = (0, Vec::new());
                let r = fields(b, |n, f| match (n, f) {
                    (1, Field::Number(v)) => id = v,
                    (4, Field::Bytes(b)) => {
                        let mut line = (0, 0);
                        fields(b, |n, f| match (n, f) {
                            (1, Field::Number(v)) => line.0 = v,
                            (2, Field::Number(v)) => line.1 = u32::try_from(v).unwrap_or(0),
                            _ => {}
                        });
                        lines.push(line);
                    }
                    _ => {}
                });
                locations.insert(id, lines);
                r
            }
            (5, Field::Bytes(b)) => {
                let mut func = (0, (0, 0, 0));
                let r = fields(b, |n, f| match (n, f) {
                    (1, Field::Number(v)) => func.0 = v,
                    (2, Field::Number(v)) => func.1 .0 = v,
                    (4, Field::Number(v)) => func.1 .1 = v,
                    (5, Field::Number(v)) => func.1 .2 = u32::try_from(v).unwrap_or(0),
                    _ => {}
                });
                functions.insert(func.0, func.1);
                r
            }
            (6, Field::Bytes(b)) => {
                strings.push(String::from_utf8_lossy(b).into_owned());
                Some(())
            }
            _ => Some(()),
        };
        ok &= read.is_some();
    })
    .filter(|()| ok && !kinds.is_empty())
    .ok_or_else(bad)?;
    let text = |i: u64| strings.get(i as usize).map_or("", String::as_str);
    let value = kinds
        .iter()
        .rposition(|(_, unit)| text(*unit) == "nanoseconds")
        .ok_or("it holds no times (a profile of memory?)")?;
    let count = kinds.iter().position(|(_, unit)| text(*unit) == "count");
    let wall = matches!(text(kinds[value].0), "wall" | "delay" | "contentions");
    let mut raw = Raw::new(if wall { Clock::Wall } else { Clock::Cpu });
    for (at, values) in &samples {
        let mut stack = Vec::new();
        for (func, line) in at.iter().filter_map(|l| locations.get(l)).flatten() {
            let (name, file, start) = functions.get(func).copied().unwrap_or_default();
            stack.push(raw.frame(RawFrame {
                name: text(name).to_string(),
                file: text(file).to_string(),
                line: *line,
                start,
            }));
        }
        stack.reverse();
        let n = count.and_then(|c| values.get(c)).copied().unwrap_or(1);
        let time = values.get(value).copied().unwrap_or(0);
        raw.add(stack, time as f64 / 1e9, n);
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(raw: &Raw) -> Vec<String> {
        let mut out: Vec<String> = raw
            .stacks
            .iter()
            .map(|(s, w)| {
                let names = s.iter().map(|i| {
                    let f = &raw.frames[*i as usize];
                    format!("{}@{}:{}", f.name, f.file, f.line)
                });
                format!("{} {w:.3}", names.collect::<Vec<_>>().join(";"))
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn profiles_of_v8() {
        let text = r#"{"nodes":[
            {"id":1,"callFrame":{"functionName":"(root)","scriptId":"0","url":"","lineNumber":-1,"columnNumber":-1},"hitCount":0,"children":[2,3]},
            {"id":2,"callFrame":{"functionName":"(idle)","scriptId":"0","url":"","lineNumber":-1,"columnNumber":-1},"hitCount":1},
            {"id":3,"callFrame":{"functionName":"","scriptId":"5","url":"file:///p/a%20b.js","lineNumber":0,"columnNumber":0},"hitCount":0,"children":[4]},
            {"id":4,"callFrame":{"functionName":"slow","scriptId":"5","url":"file:///p/a%20b.js","lineNumber":1,"columnNumber":3},"hitCount":4,"positionTicks":[{"line":3,"ticks":1},{"line":4,"ticks":3}]}],
            "startTime":0,"endTime":50000,"samples":[2,4,4,4,4],"timeDeltas":[0,10000,10000,10000,10000]}"#;
        let raw = cpuprofile(text).unwrap();
        assert_eq!(
            shown(&raw),
            [
                "(file)@/p/a b.js:0;slow@/p/a b.js:3 0.010",
                "(file)@/p/a b.js:0;slow@/p/a b.js:4 0.030",
            ]
        );
        assert_eq!(raw.samples, 4);
        assert_eq!(
            raw.frames.iter().find(|f| f.name == "slow").unwrap().start,
            2
        );
        // recognised by itself
        assert_eq!(shown(&guess(text.as_bytes()).unwrap()), shown(&raw));
    }

    #[test]
    fn recordings_of_java() {
        let text = "jdk.ExecutionSample {\n  startTime = 09:19:16.298 (2026-12-25)\n  stackTrace = [\n    \
            com.ex.One$Two.slow(int, String[]) line: 5\n    com.ex.MainKt.main(String[]) line: 9\n    ...\n  ]\n}\n";
        assert!(!is_java_tool(text));
        assert_eq!(
            shown(&guess(text.as_bytes()).unwrap()),
            ["MainKt.main@com/ex/Main.kt:9;One.Two.slow@com/ex/One.java:5 0.010"]
        );
    }

    #[test]
    fn stacks_as_text() {
        let raw = guess(b"main;f 3\nmain;f;g h 20\n").unwrap();
        assert_eq!(
            shown(&raw),
            ["main@:0;f@:0 0.003", "main@:0;f@:0;g h@:0 0.020"]
        );
        assert!(guess(b"some words\n").is_err());
        assert!(guess(b"{\"a\": 1}").is_err());
        assert!(guess(&[8, 200, 3, 250, 255]).is_err());
    }

    #[test]
    fn profiles_of_go() {
        // sample_type {samples, count}, {cpu, nanoseconds}
        fn field(n: u8, data: &[u8]) -> Vec<u8> {
            [&[n << 3 | 2, data.len() as u8], data].concat()
        }
        let strings = [
            "",
            "samples",
            "count",
            "cpu",
            "nanoseconds",
            "m.f",
            "/p/a.go",
            "m.g",
        ];
        let mut p = [
            field(1, &[8, 1, 16, 2]),
            field(1, &[8, 3, 16, 4]),
            // stack: location 1 (g put into f), 2 samples, 20 ms
            field(
                2,
                &[&field(1, &[1])[..], &field(2, &[2, 0x80, 0xDA, 0xC4, 0x09])].concat(),
            ),
            field(
                4,
                &[
                    &[8, 1][..],
                    &field(4, &[8, 2, 16, 7]),
                    &field(4, &[8, 1, 16, 3]),
                ]
                .concat(),
            ),
            field(5, &[8, 1, 16, 5, 32, 6, 40, 2]),
            field(5, &[8, 2, 16, 7, 32, 6, 40, 6]),
        ]
        .concat();
        for s in strings {
            p.extend(field(6, s.as_bytes()));
        }
        let raw = guess(&p).unwrap();
        assert_eq!(shown(&raw), ["m.f@/p/a.go:3;m.g@/p/a.go:7 0.020"]);
        assert_eq!((raw.samples, raw.clock), (2, Clock::Cpu));
        assert!(pprof(&p[..30]).is_err());
    }
}
