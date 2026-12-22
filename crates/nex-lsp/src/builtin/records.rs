//! What the tables cannot say: checksums of hex files, the line counts of
//! patches, registry values, cron times and other formats of their own.

use super::analyze::{nearest, Analysis, Fix, Hint, Level};
use super::spec::Kind;
use regex::Regex;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

macro_rules! regex {
    ($re:expr) => {{
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| Regex::new($re).expect("a valid pattern"))
    }};
}

fn hint(at: Range<usize>, text: impl Into<String>) -> Option<Hint> {
    Some(Hint {
        at,
        text: text.into(),
    })
}

/// The match of `re` on the line of `at` that `at` is in.
fn on_line<'a>(
    a: &'a Analysis,
    re: &Regex,
    at: usize,
) -> Option<(Range<usize>, regex::Captures<'a>)> {
    let line = a.line(a.line_of(at));
    let c = re.captures_iter(&a.text[line.clone()]).find(|c| {
        let m = c.get(0).expect("match");
        (line.start + m.start()..=line.start + m.end()).contains(&at)
    })?;
    let m = c.get(0).expect("match");
    Some((line.start + m.start()..line.start + m.end(), c))
}

// ----- Batch -------------------------------------------------------------

pub fn batch(a: &mut Analysis) {
    let re = regex!(r"(?mi)^[ \t]*(else)\b");
    let found: Vec<Range<usize>> = re
        .captures_iter(&a.statements)
        .filter_map(|c| c.get(1).map(|m| m.range()))
        .collect();
    for r in found {
        a.diag(
            r,
            Level::Error,
            "else must be on the line of the closing bracket: \") else (\"",
        );
    }
}

pub fn batch_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let re = regex!(
        r"(?i)%~([fdpnxsatz]*)(?:\$\w+:)?([0-9])|%%~([fdpnxsatz]*)(?:\$\w+:)?([a-z])|%([0-9*])"
    );
    let (r, c) = on_line(a, re, at)?;
    if let Some(n) = c.get(5) {
        return hint(
            r,
            match n.as_str() {
                "*" => "All parameters of the script or subroutine".to_string(),
                "0" => "The name the script was started with".to_string(),
                n => format!("Parameter {n} of the script or subroutine"),
            },
        );
    }
    let (what, of) = match (c.get(1), c.get(3)) {
        (Some(m), _) => (
            m.as_str(),
            match &c[2] {
                "0" => "this script".to_string(),
                n => format!("parameter {n}"),
            },
        ),
        (_, Some(m)) => (m.as_str(), format!("the FOR variable %%{}", &c[4])),
        _ => return None,
    };
    let mut parts: Vec<&str> = what
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'f' => "full path",
            'd' => "drive",
            'p' => "folder",
            'n' => "file name",
            'x' => "extension",
            's' => "short path",
            'a' => "attributes",
            't' => "date and time",
            _ => "size",
        })
        .collect();
    if parts.is_empty() {
        parts.push("text without the quotes around it");
    }
    hint(r, format!("The {} of {of}", parts.join(", ")))
}

// ----- Inno Setup --------------------------------------------------------

pub fn inno(a: &mut Analysis) {
    let lang = a.lang.clone();
    let sections: Vec<&str> = lang
        .entries
        .iter()
        .filter(|e| e.group == "section")
        .map(|e| e.name.trim_matches(['[', ']']))
        .collect();
    let mut found = Vec::new();
    for s in a.symbols.iter().filter(|s| s.kind == Kind::Section) {
        if sections.iter().any(|k| k.eq_ignore_ascii_case(&s.name)) {
            continue;
        }
        if let Some(k) = nearest(&s.name, sections.iter().copied()) {
            found.push((s.at.clone(), format!("Unknown section [{}]", s.name), k));
        }
    }
    let re = regex!(r"(?m)^[ \t]*(\w+)[ \t]*=");
    let directives: Vec<&str> = lang
        .entries
        .iter()
        .filter(|e| e.group == "directive")
        .map(|e| e.name.as_str())
        .collect();
    let known = |n: &str| {
        lang.entry(n, Some("setup")).is_some()
            || lang.keywords.iter().any(|k| k.eq_ignore_ascii_case(n))
    };
    for c in re.captures_iter(&a.statements) {
        let m = c.get(1).expect("a name");
        if a.section_at(m.start()) != Some("setup") || known(m.as_str()) {
            continue;
        }
        if let Some(k) = nearest(m.as_str(), directives.iter().copied()) {
            found.push((
                m.range(),
                format!("Unknown directive \"{}\"", m.as_str()),
                k,
            ));
        }
    }
    let flags = regex!(r"(?mi)\bflags:[ \t]*(\w+(?: +\w+)*)");
    for c in flags.captures_iter(&a.full_statements) {
        let m = c.get(1).expect("the flags");
        let section = a.section_at(m.start()).map(str::to_string);
        let Some(e) = lang.entry("Flags:", section.as_deref()) else {
            continue;
        };
        if e.section != section {
            continue;
        }
        let mut at = m.start();
        for w in m.as_str().split(' ') {
            let r = at..at + w.len();
            at = r.end + 1;
            if w.is_empty() || e.values.iter().any(|v| v.eq_ignore_ascii_case(w)) {
                continue;
            }
            if let Some(k) = nearest(w, e.values.iter().map(String::as_str)) {
                found.push((r, format!("Unknown flag \"{w}\""), k));
            }
        }
    }
    typos(a, found);
}

/// Reports names that are slips for known ones, with the change to those.
fn typos(a: &mut Analysis, found: Vec<(Range<usize>, String, &str)>) {
    for (at, what, meant) in found {
        a.diag_fix(
            at.clone(),
            Level::Error,
            format!("{what}: is it {meant}?"),
            Fix {
                title: format!("Change to {meant}"),
                at,
                text: meant.to_string(),
            },
        );
    }
}

// ----- Tcl ---------------------------------------------------------------

/// Tcl counts braces everywhere, also in the comments and strings inside
/// a braced word; only a string outside of all braces hides them.
pub fn tcl(a: &mut Analysis) {
    let b = a.text.as_bytes();
    let mut stack = Vec::new();
    let mut stray = None;
    let mut i = 0;
    while i < b.len() {
        if stack.is_empty() && (a.scan.in_comment(i) || a.scan.in_string(i)) {
            i += 1;
            continue;
        }
        match b[i] {
            b'\\' => i += 1,
            b'{' => stack.push(i),
            b'}' if stack.pop().is_none() => {
                stray = Some(i);
                break;
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(i) = stray {
        a.diag(i..i + 1, Level::Error, "This } closes nothing");
    } else if let Some(i) = stack.first().copied() {
        a.diag(i..i + 1, Level::Error, "This { has no }");
    }
}

// ----- INI and properties ------------------------------------------------

/// Keys set twice in a section. One that is there more often is a list
/// (`extension=` in php.ini).
fn repeated(a: &mut Analysis, level: Level) {
    let mut keys: HashMap<(Option<usize>, String), Vec<Range<usize>>> = HashMap::new();
    for s in a.symbols.iter().filter(|s| s.kind == Kind::Property) {
        keys.entry((s.parent, a.key(&s.name)))
            .or_default()
            .push(s.at.clone());
    }
    for (_, at) in keys.into_iter().filter(|(_, at)| at.len() == 2) {
        let line = a.line_of(at[0].start) + 1;
        let name = a.text[at[1].clone()].to_string();
        a.diag(
            at[1].clone(),
            level,
            format!("\"{name}\" is already set in line {line}"),
        );
    }
}

pub fn ini(a: &mut Analysis) {
    if !a.file.ends_with(".inf") {
        repeated(a, Level::Info);
    }
}

/// Which file of git or EditorConfig this is.
pub fn props_kind(file: &str) -> &'static str {
    match file {
        ".editorconfig" => "editorconfig",
        ".gitconfig" | "gitconfig" => "gitconfig",
        ".gitmodules" => "gitmodules",
        ".gitattributes" => "gitattributes",
        _ => "",
    }
}

pub fn props(a: &mut Analysis) {
    if a.file.ends_with(".properties") {
        repeated(a, Level::Warning);
    }
    if a.file != ".editorconfig" {
        return;
    }
    let lang = a.lang.clone();
    let known: Vec<&str> = lang
        .entries
        .iter()
        .filter(|e| e.section.as_deref() == Some("editorconfig"))
        .map(|e| e.name.as_str())
        .collect();
    let mut wrong = Vec::new();
    let mut values = Vec::new();
    for s in a.symbols.iter().filter(|s| s.kind == Kind::Property) {
        let entry = lang
            .entry(&s.name, Some("editorconfig"))
            .filter(|e| e.section.as_deref() == Some("editorconfig"));
        let Some(e) = entry else {
            if let Some(k) = nearest(&s.name, known.iter().copied()) {
                wrong.push((s.at.clone(), format!("Unknown property \"{}\"", s.name), k));
            }
            continue;
        };
        let line = &a.scan.text[s.at.end..s.full.end];
        let Some(eq) = line.find('=') else { continue };
        let value = line[eq + 1..].trim();
        if value.is_empty() || e.values.is_empty() {
            continue;
        }
        let number = e.values.iter().any(|v| v == "4");
        let fits = value.eq_ignore_ascii_case("unset")
            || e.values.iter().any(|v| v.eq_ignore_ascii_case(value))
            || number && value.parse::<u32>().is_ok();
        if !fits {
            let start =
                s.at.end + eq + 1 + (line[eq + 1..].len() - line[eq + 1..].trim_start().len());
            values.push((
                start..start + value.len(),
                format!("{} is one of: {}", e.name, e.values.join(", ")),
            ));
        }
    }
    typos(a, wrong);
    for (at, message) in values {
        a.diag(at, Level::Error, message);
    }
}

// ----- Registry files ----------------------------------------------------

const HIVES: &[(&str, &str)] = &[
    ("HKEY_LOCAL_MACHINE", "Settings of the computer, for all users (HKLM)"),
    ("HKEY_CURRENT_USER", "Settings of the user who is signed in (HKCU)"),
    ("HKEY_CLASSES_ROOT", "File types and COM classes: HKLM\\Software\\Classes and HKCU\\Software\\Classes together (HKCR)"),
    ("HKEY_USERS", "Settings of every user whose profile is loaded, by security identifier (HKU)"),
    ("HKEY_CURRENT_CONFIG", "The hardware profile used since the start of Windows (HKCC)"),
    ("HKEY_PERFORMANCE_DATA", "Performance counters, not stored on disk"),
    ("HKEY_DYN_DATA", "Hardware data of Windows 95, 98 and ME"),
];

pub fn registry(a: &mut Analysis) {
    let first = a
        .text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let first = first.trim_start_matches('\u{feff}');
    if !first.is_empty()
        && !first.eq_ignore_ascii_case("Windows Registry Editor Version 5.00")
        && !first.eq_ignore_ascii_case("REGEDIT4")
    {
        let r = a.line(0);
        a.diag_fix(
            r.start..r.end.max(r.start + 1).min(a.text.len()),
            Level::Error,
            "The first line must be \"Windows Registry Editor Version 5.00\" or \"REGEDIT4\""
                .into(),
            Fix {
                title: "Add \"Windows Registry Editor Version 5.00\"".into(),
                at: 0..0,
                text: "Windows Registry Editor Version 5.00\r\n\r\n".into(),
            },
        );
    }
    let mut typed = Vec::new();
    let mut found: Vec<(Range<usize>, String)> = Vec::new();
    for s in a.symbols.iter().filter(|s| s.kind == Kind::Section) {
        let hive = s.name.split('\\').next().unwrap_or("");
        if HIVES.iter().any(|(h, _)| h.eq_ignore_ascii_case(hive)) {
            continue;
        }
        let at = s.at.start..s.at.start + hive.len();
        let short = match hive.to_ascii_uppercase().as_str() {
            "HKLM" => Some("HKEY_LOCAL_MACHINE"),
            "HKCU" => Some("HKEY_CURRENT_USER"),
            "HKCR" => Some("HKEY_CLASSES_ROOT"),
            "HKU" => Some("HKEY_USERS"),
            "HKCC" => Some("HKEY_CURRENT_CONFIG"),
            _ => nearest(hive, HIVES.iter().map(|h| h.0)),
        };
        match short {
            Some(k) => typed.push((at, format!("Unknown root key \"{hive}\""), k)),
            None => found.push((at, format!("Unknown root key \"{hive}\""))),
        }
    }
    let value = regex!(r#"(?m)^[ \t]*(?:"(?:[^"\\\n]|\\.)*"|@)[ \t]*=[ \t]*([^\n]*?)[ \t]*$"#);
    for c in value.captures_iter(&a.statements) {
        let m = c.get(1).expect("the value");
        if let Err(e) = registry_value(m.as_str()) {
            let r = m.range();
            found.push((
                r.start..r.end.max(r.start + 1).min(a.text.len()),
                e.to_string(),
            ));
        }
    }
    typos(a, typed);
    for (at, message) in found {
        a.diag(at, Level::Error, message);
    }
}

/// What a value of a .reg file holds, or what is wrong with it.
fn registry_value(v: &str) -> Result<String, &'static str> {
    let lower = v.to_ascii_lowercase();
    if v == "-" {
        return Ok("Deletes the value".into());
    }
    if let Some(s) = v.strip_prefix('"') {
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if !matches!(chars.next(), Some('\\' | '"')) {
                        return Err("A backslash in a string is written \\\\");
                    }
                }
                '"' => {
                    let rest = chars.as_str().trim();
                    return if rest.is_empty() || rest.starts_with(';') {
                        Ok("REG_SZ: a string".into())
                    } else {
                        Err("There is something behind the string")
                    };
                }
                _ => {}
            }
        }
        return Err("This string is not closed");
    }
    if let Some(h) = lower.strip_prefix("dword:") {
        let h = h.split(';').next().unwrap_or("").trim();
        return match u32::from_str_radix(h, 16) {
            Ok(n) if h.len() <= 8 => Ok(format!("REG_DWORD: {n} (0x{n:08x})")),
            _ => Err("dword: needs 1 to 8 hexadecimal digits"),
        };
    }
    if let Some(rest) = lower.strip_prefix("hex") {
        let (kind, bytes) = rest.split_once(':').ok_or("hex needs a colon")?;
        let kind = match kind {
            "" => 3,
            k => k
                .strip_prefix('(')
                .and_then(|k| k.strip_suffix(')'))
                .and_then(|k| u32::from_str_radix(k, 16).ok())
                .ok_or("The type in brackets is a hexadecimal number")?,
        };
        let mut data = Vec::new();
        let bytes = bytes.split(';').next().unwrap_or("");
        let all: Vec<&str> = bytes.split(',').map(str::trim).collect();
        for (i, b) in all.iter().enumerate() {
            if b.is_empty() && (all.len() == 1 || i == all.len() - 1) {
                continue;
            }
            match u8::from_str_radix(b, 16) {
                Ok(n) if b.len() <= 2 => data.push(n),
                _ => return Err("Bytes are two hexadecimal digits, separated by commas"),
            }
        }
        let text = || {
            let units: Vec<u16> = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect();
            String::from_utf16_lossy(&units)
        };
        return Ok(match kind {
            0 => format!("REG_NONE: {} bytes", data.len()),
            1 => format!("REG_SZ: \"{}\"", text().trim_end_matches('\0')),
            2 => format!("REG_EXPAND_SZ: \"{}\"", text().trim_end_matches('\0')),
            4 if data.len() == 4 => format!(
                "REG_DWORD: {}",
                u32::from_le_bytes([data[0], data[1], data[2], data[3]])
            ),
            7 => format!(
                "REG_MULTI_SZ:\n{}",
                text().trim_end_matches('\0').replace('\0', "\n")
            ),
            0xb if data.len() == 8 => format!(
                "REG_QWORD: {}",
                data.iter().rev().fold(0u64, |n, b| n << 8 | *b as u64)
            ),
            3 => format!("REG_BINARY: {} bytes", data.len()),
            k => format!("Type {k}: {} bytes", data.len()),
        });
    }
    Err("A value is a \"string\", dword:, hex: or - to delete it")
}

pub fn registry_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let (r, _) = statement_at(a, at);
    let line = &a.statements[r.clone()];
    if let Some(eq) = regex!(r#"^[ \t]*(?:"(?:[^"\\]|\\.)*"|@)[ \t]*="#).find(line) {
        let v = &line[eq.end()..];
        let lead = v.len() - v.trim_start().len();
        let v = v.trim();
        let start = r.start + eq.end() + lead;
        let text = registry_value(v).ok()?;
        return hint(start..start + v.len(), text);
    }
    HIVES.iter().find_map(|(h, doc)| {
        let w = a.word_at(at);
        a.text[w.clone()].eq_ignore_ascii_case(h).then(|| Hint {
            at: w,
            text: format!("{h}\n\n{doc}"),
        })
    })
}

/// The statement around `at`, and whether it is the first one.
fn statement_at(a: &Analysis, at: usize) -> (Range<usize>, bool) {
    let from = a.statements[..at].rfind('\n').map_or(0, |i| i + 1);
    let to = a.statements[at..]
        .find('\n')
        .map_or(a.statements.len(), |i| at + i);
    (from..to, from == 0)
}

// ----- Spice -------------------------------------------------------------

pub fn spice_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let r = a.line(a.line_of(at));
    let line = &a.scan.code[r.clone()];
    let first = line.split_whitespace().next()?;
    let start = r.start + line.find(first)?;
    if !(start..=start + first.len()).contains(&at) || a.key(first) == "end" {
        return None;
    }
    let f: Vec<&str> = line.split_whitespace().collect();
    let two = |what: &str| {
        let nodes = f.get(1..3)?.join(" and ");
        let value = f.get(3..)?.join(" ");
        Some(match value.is_empty() {
            true => format!("{what} between {nodes}"),
            false => format!("{what} between {nodes}: {value}"),
        })
    };
    let text = match first.chars().next()?.to_ascii_uppercase() {
        'R' => two("Resistor")?,
        'C' => two("Capacitor")?,
        'L' => two("Inductor")?,
        'V' => two("Voltage source")?,
        'I' => two("Current source")?,
        'D' => two("Diode")?,
        'B' => two("Behavioral source")?,
        'E' => two("Voltage controlled voltage source")?,
        'F' => two("Current controlled current source")?,
        'G' => two("Voltage controlled current source")?,
        'H' => two("Current controlled voltage source")?,
        'Q' if f.len() >= 5 => format!(
            "Bipolar transistor: collector {}, base {}, emitter {}, then its model",
            f[1], f[2], f[3]
        ),
        'M' if f.len() >= 6 => format!(
            "MOSFET: drain {}, gate {}, source {}, bulk {}, model {}",
            f[1], f[2], f[3], f[4], f[5]
        ),
        'J' if f.len() >= 5 => format!(
            "Junction field effect transistor: drain {}, gate {}, source {}, model {}",
            f[1], f[2], f[3], f[4]
        ),
        'K' if f.len() >= 4 => format!("Coupling of {} and {}: {}", f[1], f[2], f[3]),
        'S' if f.len() >= 6 => format!(
            "Switch between {} and {}, controlled by {} and {}, model {}",
            f[1], f[2], f[3], f[4], f[5]
        ),
        'X' if f.len() >= 2 => {
            let end = f
                .iter()
                .position(|w| w.contains('=') || w.eq_ignore_ascii_case("params:"));
            let f = &f[1..end.unwrap_or(f.len()).max(1)];
            let (name, nodes) = f.split_last()?;
            format!("Subcircuit {name}, connected to {}", nodes.join(", "))
        }
        _ => return None,
    };
    hint(start..start + first.len(), text)
}

// ----- MIB files ---------------------------------------------------------

/// Object identifiers every MIB builds on.
const OIDS: &[(&str, &str)] = &[
    ("ccitt", "0"),
    ("iso", "1"),
    ("joint-iso-ccitt", "2"),
    ("org", "1.3"),
    ("dod", "1.3.6"),
    ("internet", "1.3.6.1"),
    ("directory", "1.3.6.1.1"),
    ("mgmt", "1.3.6.1.2"),
    ("mib-2", "1.3.6.1.2.1"),
    ("system", "1.3.6.1.2.1.1"),
    ("interfaces", "1.3.6.1.2.1.2"),
    ("ip", "1.3.6.1.2.1.4"),
    ("icmp", "1.3.6.1.2.1.5"),
    ("tcp", "1.3.6.1.2.1.6"),
    ("udp", "1.3.6.1.2.1.7"),
    ("transmission", "1.3.6.1.2.1.10"),
    ("snmp", "1.3.6.1.2.1.11"),
    ("experimental", "1.3.6.1.3"),
    ("private", "1.3.6.1.4"),
    ("enterprises", "1.3.6.1.4.1"),
    ("security", "1.3.6.1.5"),
    ("snmpV2", "1.3.6.1.6"),
    ("snmpDomains", "1.3.6.1.6.1"),
    ("snmpProxys", "1.3.6.1.6.2"),
    ("snmpModules", "1.3.6.1.6.3"),
];

pub fn oid_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let w = a.word_at(at);
    let name = a.text.get(w.clone())?;
    let re = regex!(
        r"(?m)^[ \t]*([a-z][\w-]*)[ \t\r\n]+(?:OBJECT[ \t\r\n]+IDENTIFIER|OBJECT-TYPE|OBJECT-IDENTITY|MODULE-IDENTITY|NOTIFICATION-TYPE|OBJECT-GROUP|NOTIFICATION-GROUP|MODULE-COMPLIANCE|AGENT-CAPABILITIES)\b[^:]*(?::[^:][^:]*)*?::=[ \t\r\n]*\{([^{}]*)\}"
    );
    let parents: HashMap<&str, &str> = re
        .captures_iter(&a.scan.code)
        .map(|c| {
            (
                c.get(1).expect("name").as_str(),
                c.get(2).expect("oid").as_str(),
            )
        })
        .collect();
    let mut tail: Vec<String> = Vec::new();
    let mut current = name.to_string();
    for _ in 0..64 {
        if let Some((_, n)) = OIDS.iter().find(|(k, _)| *k == current) {
            tail.push(n.to_string());
            tail.reverse();
            return hint(w, format!("{name}\n\nObject identifier {}", tail.join(".")));
        }
        let parts = parents.get(current.as_str())?;
        let mut words = parts.split_whitespace();
        let parent = words.next()?;
        // `{ iso org(3) dod(6) 1 }`
        let numbers: Vec<&str> = words
            .map(|w| {
                w.rsplit_once('(')
                    .map_or(w, |(_, n)| n.trim_end_matches(')'))
            })
            .collect();
        if numbers.iter().any(|n| n.parse::<u32>().is_err()) {
            return None;
        }
        tail.push(numbers.join("."));
        current = parent.to_string();
    }
    None
}

// ----- nnCron ------------------------------------------------------------

const FIELDS: [(&str, u32, u32); 6] = [
    ("minute", 0, 59),
    ("hour", 0, 23),
    ("day of the month", 1, 31),
    ("month", 1, 12),
    ("day of the week", 0, 7),
    ("year", 1970, 2199),
];

fn time_line() -> &'static Regex {
    regex!(r"(?mi)^[ \t]*Time:[ \t]*([-\d*/,]+(?:[ \t]+[-\d*/,]+){4,5})[ \t]*$")
}

/// A line of a classic crontab: the five fields and a command.
fn classic_line() -> &'static Regex {
    regex!(r"(?mi)^[ \t]*([\d*][-\d*/,]*(?:[ \t]+[-\w*/,]+){4})[ \t]+\S")
}

pub fn cron(a: &mut Analysis) {
    let mut found = Vec::new();
    let lines = time_line()
        .captures_iter(&a.statements)
        .chain(classic_line().captures_iter(&a.statements));
    for c in lines {
        let m = c.get(1).expect("the fields");
        // five numbers can be anything
        if !m.as_str().contains('*') {
            continue;
        }
        let mut at = m.start();
        let mut n = 0;
        for w in m.as_str().split([' ', '\t']) {
            let r = at..at + w.len();
            at = r.end + 1;
            if w.is_empty() {
                continue;
            }
            let (name, min, max) = FIELDS[n.min(5)];
            n += 1;
            for part in w.split(',') {
                let range = part.split('/').next().unwrap_or("");
                let numbers: Vec<Option<u32>> = range.split('-').map(|x| x.parse().ok()).collect();
                let wrong = numbers.iter().flatten().any(|x| *x < min || *x > max);
                if wrong {
                    found.push((r.clone(), format!("The {name} is {min} to {max}")));
                } else if let [Some(x), Some(y)] = numbers[..] {
                    if x > y {
                        found.push((r.clone(), format!("{x}-{y} runs backwards")));
                    }
                }
            }
        }
    }
    for (at, message) in found {
        a.diag(at, Level::Error, message);
    }
}

pub fn cron_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let (_, c) = on_line(a, time_line(), at).or_else(|| on_line(a, classic_line(), at))?;
    let line = a.line(a.line_of(at));
    let m = c.get(1)?;
    let f: Vec<&str> = m.as_str().split_whitespace().collect();
    hint(line.start + m.start()..line.start + m.end(), cron_text(&f))
}

/// "At 09:30, on Monday to Friday" for cron fields.
fn cron_text(f: &[&str]) -> String {
    const DAYS: [&str; 8] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    const MONTHS: [&str; 13] = [
        "",
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let named = |field: &str, names: &[&str]| -> String {
        let name = |n: &str| match n.parse::<usize>().ok().and_then(|n| names.get(n)) {
            Some(s) => s.to_string(),
            None => n.to_string(),
        };
        let parts: Vec<String> = field
            .split(',')
            .map(|p| match p.split_once('-') {
                Some((x, y)) => format!("{} to {}", name(x), name(y)),
                None => name(p),
            })
            .collect();
        parts.join(", ")
    };
    let every = |field: &str, unit: &str| -> String {
        match field.split_once('/') {
            Some(("*", n)) => format!("every {n} {unit}s"),
            Some((r, n)) => format!("every {n} {unit}s in {r}"),
            None if field == "*" => format!("every {unit}"),
            None => format!("{unit} {field}"),
        }
    };
    let number = |s: &str| s.parse::<u32>().ok();
    let mut out = match (number(f[0]), number(f[1])) {
        (Some(m), Some(h)) => format!("At {h:02}:{m:02}"),
        (Some(m), None) => format!("At minute {m} of {}", every(f[1], "hour")),
        _ => {
            let mut s = every(f[0], "minute");
            if f[1] != "*" {
                s.push_str(&format!(" during {}", every(f[1], "hour")));
            }
            s[..1].to_uppercase() + &s[1..]
        }
    };
    if f[2] != "*" {
        out.push_str(&format!(", {}", every(f[2], "day")));
        if !f[2].contains('/') {
            out.push_str(" of the month");
        }
    }
    if f[3] != "*" {
        out.push_str(&format!(", in {}", named(f[3], &MONTHS)));
    }
    if f[4] != "*" {
        out.push_str(&format!(", on {}", named(f[4], &DAYS)));
    }
    if let Some(y) = f.get(5).filter(|y| **y != "*") {
        out.push_str(&format!(", in {y}"));
    }
    out
}

// ----- txt2tags ----------------------------------------------------------

pub fn txt2tags(a: &mut Analysis) {
    let heading =
        regex!(r"^[ \t]*(=+|\++)[ \t]*([^=+\s](?:.*[^=+\s])?)[ \t]*(=+|\++)(?:\[[\w-]*\])?[ \t]*$");
    let mut fence: Option<(&str, Range<usize>)> = None;
    let mut found: Vec<(usize, Range<usize>, usize)> = Vec::new();
    for n in 0..a.lines.len() {
        let r = a.line(n);
        let line = &a.text[r.clone()];
        let mark = ["```", "\"\"\"", "'''"]
            .into_iter()
            .find(|m| line.trim_end() == *m);
        match (&fence, mark) {
            (Some((open, _)), Some(m)) if *open == m => fence = None,
            (None, Some(m)) => fence = Some((m, r.start..r.start + 3)),
            (None, None) => {
                if let Some(c) = heading.captures(line) {
                    if c[1] == c[3] && c[1].len() <= 5 {
                        let m = c.get(2).expect("title");
                        found.push((c[1].len(), r.start + m.start()..r.start + m.end(), r.start));
                    }
                }
            }
            _ => {}
        }
    }
    if let Some((mark, at)) = fence {
        a.diag(at, Level::Error, format!("This {mark} block is not closed"));
    }
    for (i, (level, at, start)) in found.iter().enumerate() {
        let end = found[i + 1..]
            .iter()
            .find(|f| f.0 <= *level)
            .map_or(a.text.len(), |f| f.2);
        let title = a.text[at.clone()].to_string();
        a.add_symbol(&title, Kind::Section, at.clone(), *start..end);
    }
    nest(a);
}

/// Lists symbols under the ones they are inside of.
fn nest(a: &mut Analysis) {
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..a.symbols.len() {
        let at = a.symbols[i].at.start;
        while stack.last().is_some_and(|p| a.symbols[*p].full.end <= at) {
            stack.pop();
        }
        a.symbols[i].parent = stack.last().copied();
        stack.push(i);
    }
}

// ----- patches -----------------------------------------------------------

fn hunk_header() -> &'static Regex {
    regex!(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)")
}

struct Hunk {
    line: usize,
    /// First line and number of lines, before and after.
    said: [usize; 4],
    old: usize,
    new: usize,
    end: usize,
}

fn hunks(a: &Analysis) -> Vec<Hunk> {
    let line = |n: usize| &a.text[a.line(n)];
    let count = a.lines.len();
    let mut out = Vec::new();
    let mut n = 0;
    while n < count {
        let Some(c) = hunk_header().captures(line(n)) else {
            n += 1;
            continue;
        };
        let num = |i: usize, or: usize| c.get(i).map_or(or, |m| m.as_str().parse().unwrap_or(or));
        let said = [num(1, 0), num(2, 1), num(3, 0), num(4, 1)];
        let (mut old, mut new) = (0, 0);
        let mut end = n + 1;
        while end < count {
            let l = line(end);
            let full = old >= said[1] && new >= said[3];
            // the end of the patch, or the next file
            if full
                && (l.is_empty()
                    || l.starts_with("-- ")
                    || l == "--"
                    || l.starts_with("--- ")
                        && end + 1 < count
                        && line(end + 1).starts_with("+++ "))
            {
                break;
            }
            match l.as_bytes().first() {
                Some(b' ') => (old, new) = (old + 1, new + 1),
                Some(b'-') => old += 1,
                Some(b'+') => new += 1,
                Some(b'\\') => {}
                // an empty context line whose space an editor removed
                None if end + 1 < count => (old, new) = (old + 1, new + 1),
                _ => break,
            }
            end += 1;
        }
        out.push(Hunk {
            line: n,
            said,
            old,
            new,
            end,
        });
        n = end;
    }
    out
}

pub fn diff(a: &mut Analysis) {
    let hunks = hunks(a);
    let in_hunk = |n: usize| {
        let i = hunks.partition_point(|h| h.end <= n);
        hunks.get(i).is_some_and(|h| h.line <= n)
    };
    let mut files: Vec<(Range<usize>, usize)> = Vec::new();
    for n in 0..a.lines.len() {
        let r = a.line(n);
        let line = &a.text[r.clone()];
        if in_hunk(n) {
            continue;
        }
        let Some(name) = line.strip_prefix("+++ ") else {
            continue;
        };
        // a deleted file is named before
        let (r, name, skip) = if name.starts_with("/dev/null") && n > 0 {
            let p = a.line(n - 1);
            (p.clone(), a.text[p].strip_prefix("--- ").unwrap_or(name), 4)
        } else {
            (r, name, 4)
        };
        let name = name.split('\t').next().unwrap_or(name).trim_end();
        let lead = if name.starts_with("a/") || name.starts_with("b/") {
            2
        } else {
            0
        };
        let start = r.start + skip + lead;
        files.push((
            start..r.start + skip + name.len(),
            a.line(n.saturating_sub(1)).start,
        ));
    }
    for (i, (at, start)) in files.iter().enumerate() {
        let end = files.get(i + 1).map_or(a.text.len(), |f| f.1);
        let name = a.text[at.clone()].to_string();
        a.add_symbol(&name, Kind::File, at.clone(), *start..end);
    }
    for h in &hunks {
        let r = a.line(h.line);
        let end = a.line(h.end.max(h.line + 1) - 1).end;
        let head = a.text[r.clone()].to_string();
        let c = hunk_header().captures(&head).expect("a header");
        let title = match c[5].trim() {
            "" => format!("Line {}", h.said[2]),
            t => format!("Line {}: {t}", h.said[2]),
        };
        a.add_symbol(&title, Kind::Method, r.clone(), r.start..end);
        if (h.old, h.new) != (h.said[1], h.said[3]) {
            let numbers = r.start..r.start + c.get(5).expect("rest").start();
            a.diag_fix(
                numbers.clone(),
                Level::Error,
                format!(
                    "The header says {} lines before and {} after, the hunk has {} and {}",
                    h.said[1], h.said[3], h.old, h.new
                ),
                Fix {
                    title: "Correct the line counts".into(),
                    at: numbers,
                    text: format!("@@ -{},{} +{},{} @@", h.said[0], h.old, h.said[2], h.new),
                },
            );
        }
    }
    a.symbols
        .sort_by_key(|s| (s.full.start, usize::MAX - s.full.end));
    a.by_name.clear();
    nest(a);
}

pub fn diff_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let n = a.line_of(at);
    let h = hunks(a).into_iter().find(|h| h.line == n)?;
    let (mut added, mut removed) = (0, 0);
    for i in h.line + 1..h.end {
        match a.text[a.line(i)].as_bytes().first() {
            Some(b'+') => added += 1,
            Some(b'-') => removed += 1,
            _ => {}
        }
    }
    let lines = |from: usize, count: usize| match count {
        0 => "no lines".to_string(),
        1 => format!("line {from}"),
        c => format!("lines {from} to {}", from + c - 1),
    };
    hint(
        a.line(n),
        format!(
            "Before: {}\nAfter: {}\n{added} added, {removed} removed",
            lines(h.said[0], h.said[1]),
            lines(h.said[2], h.said[3]),
        ),
    )
}

// ----- hex files ---------------------------------------------------------

/// Two hexadecimal digits at each place; `None` for anything else.
fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(2) {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    b.as_chunks::<2>()
        .0
        .iter()
        .map(|p| Some(digit(p[0])? << 4 | digit(p[1])?))
        .collect()
}

/// Reports a wrong checksum with the right one as its fix.
fn checksum(a: &mut Analysis, at: Range<usize>, right: u8) {
    a.diag_fix(
        at.clone(),
        Level::Error,
        format!("Wrong checksum: it should be {right:02X}"),
        Fix {
            title: format!("Change the checksum to {right:02X}"),
            at,
            text: format!("{right:02X}"),
        },
    );
}

pub fn ihex(a: &mut Analysis) {
    let mut end = None;
    let mut last = 0;
    for n in 0..a.lines.len() {
        let r = a.line(n);
        let line = a.text[r.clone()].trim_end();
        if line.trim().is_empty() {
            continue;
        }
        last = n;
        let r = r.start..r.start + line.len();
        let Some(rest) = line.strip_prefix(':') else {
            a.diag(r, Level::Error, "A record starts with a colon");
            continue;
        };
        let Some(b) = hex_bytes(rest) else {
            a.diag(
                r,
                Level::Error,
                "A record is made of pairs of hexadecimal digits",
            );
            continue;
        };
        if b.len() < 5 || b.len() != b[0] as usize + 5 {
            let message = match b.first() {
                Some(len) => format!(
                    "The record says {len} data bytes, it has {}",
                    b.len().saturating_sub(5)
                ),
                None => "This record is empty".into(),
            };
            a.diag(r, Level::Error, message);
            continue;
        }
        if let Some(e) = end {
            a.diag(
                r.clone(),
                Level::Warning,
                format!("The file ends in line {e}"),
            );
        }
        let sum = b[..b.len() - 1].iter().fold(0u8, |s, x| s.wrapping_add(*x));
        let right = sum.wrapping_neg();
        if right != b[b.len() - 1] {
            checksum(a, r.end - 2..r.end, right);
        }
        let size = match b[3] {
            0 => b[0],
            1 => 0,
            2 | 4 => 2,
            3 | 5 => 4,
            t => {
                a.diag(
                    r.start + 7..r.start + 9,
                    Level::Error,
                    format!("Record type {t:02X} is unknown"),
                );
                b[0]
            }
        };
        if size != b[0] {
            a.diag(
                r.start + 1..r.start + 3,
                Level::Error,
                format!("Record type {:02X} has {size} data bytes", b[3]),
            );
        }
        if b[3] == 1 && end.is_none() {
            end = Some(n + 1);
        }
    }
    if end.is_none() && !a.text.trim().is_empty() {
        let r = a.line(last);
        a.diag(
            r,
            Level::Warning,
            "The end-of-file record :00000001FF is missing",
        );
    }
}

pub fn ihex_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let n = a.line_of(at);
    let r = a.line(n);
    let b = hex_bytes(a.text[r.clone()].trim().strip_prefix(':')?)?;
    if b.len() < 5 {
        return None;
    }
    let low = u16::from_be_bytes([b[1], b[2]]) as u32;
    let data = &b[4..b.len() - 1];
    let word = |d: &[u8]| d.iter().fold(0u32, |n, x| n << 8 | *x as u32);
    let text = match b[3] {
        0 => {
            // the last record before that sets the upper address
            let base = (0..n)
                .rev()
                .take(200_000)
                .find_map(|i| {
                    let l = a.text[a.line(i)].trim();
                    let kind = l.get(7..9)?;
                    let value = u32::from_str_radix(l.get(9..13)?, 16).ok()?;
                    match kind {
                        "02" => Some(value << 4),
                        "04" => Some(value << 16),
                        _ => None,
                    }
                })
                .unwrap_or(0);
            let from = base + low;
            let to = from + data.len().max(1) as u32 - 1;
            format!(
                "Data: {} bytes, addresses 0x{from:08X} to 0x{to:08X}\n{}",
                data.len(),
                printable(data)
            )
        }
        1 => "End of the file".into(),
        2 => format!(
            "Extended segment address: 0x{:05X} is added from here",
            word(data) << 4
        ),
        3 => format!(
            "Start address for 80x86 processors (CS:IP): {:08X}",
            word(data)
        ),
        4 => format!(
            "Extended linear address: 0x{:08X} is added from here",
            word(data) << 16
        ),
        5 => format!("Start address (EIP): 0x{:08X}", word(data)),
        t => format!("Unknown record type {t:02X}"),
    };
    hint(r, text)
}

fn printable(data: &[u8]) -> String {
    data.iter()
        .map(|b| match b {
            0x20..=0x7e => *b as char,
            _ => '.',
        })
        .collect()
}

/// Bytes of the address of an S-record type.
fn srec_address(kind: u8) -> Option<usize> {
    match kind {
        b'0' | b'1' | b'5' | b'9' => Some(2),
        b'2' | b'6' | b'8' => Some(3),
        b'3' | b'7' => Some(4),
        _ => None,
    }
}

pub fn srec(a: &mut Analysis) {
    for n in 0..a.lines.len() {
        let r = a.line(n);
        let line = a.text[r.clone()].trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let r = r.start..r.start + line.len();
        let kind = line.as_bytes().get(1).copied().unwrap_or(0);
        let size = srec_address(kind).filter(|_| line.starts_with('S'));
        let Some(size) = size else {
            a.diag(r, Level::Error, "A record starts with S0 to S3 or S5 to S9");
            continue;
        };
        let Some(b) = line.get(2..).and_then(hex_bytes) else {
            a.diag(
                r,
                Level::Error,
                "A record is made of pairs of hexadecimal digits",
            );
            continue;
        };
        if b.len() < size + 2 || b.len() != b[0] as usize + 1 {
            let said = b.first().copied().unwrap_or(0);
            let has = b.len().saturating_sub(1);
            a.diag(
                r,
                Level::Error,
                format!("The record says {said} bytes follow, there are {has}"),
            );
            continue;
        }
        let right = !b[..b.len() - 1].iter().fold(0u8, |s, x| s.wrapping_add(*x));
        if right != b[b.len() - 1] {
            checksum(a, r.end - 2..r.end, right);
        }
    }
}

pub fn srec_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let r = a.line(a.line_of(at));
    let line = a.text[r.clone()].trim();
    let kind = *line.as_bytes().get(1)?;
    let size = srec_address(kind).filter(|_| line.starts_with('S'))?;
    let b = hex_bytes(line.get(2..)?)?;
    if b.len() < size + 2 {
        return None;
    }
    let address = b[1..=size].iter().fold(0u32, |n, x| n << 8 | *x as u32);
    let data = &b[size + 1..b.len() - 1];
    let text = match kind {
        b'0' => format!("Header: {}", printable(data)),
        b'1'..=b'3' => format!(
            "Data: {} bytes, addresses 0x{address:08X} to 0x{:08X}\n{}",
            data.len(),
            address.wrapping_add(data.len().max(1) as u32 - 1),
            printable(data)
        ),
        b'5' | b'6' => format!("Number of data records: {address}"),
        _ => format!("End of the file, start address 0x{address:08X}"),
    };
    hint(r, text)
}

fn tek_value(c: u8) -> Option<u32> {
    Some(match c {
        b'0'..=b'9' => c - b'0',
        b'A'..=b'Z' => c - b'A' + 10,
        b'$' => 36,
        b'%' => 37,
        b'.' => 38,
        b'_' => 39,
        b'a'..=b'z' => c - b'a' + 40,
        _ => return None,
    } as u32)
}

pub fn tehex(a: &mut Analysis) {
    for n in 0..a.lines.len() {
        let r = a.line(n);
        let line = a.text[r.clone()].trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let r = r.start..r.start + line.len();
        let b = line.as_bytes();
        let known = b.iter().all(|c| tek_value(*c).is_some());
        if b[0] != b'%' || b.len() < 6 || !known {
            a.diag(
                r,
                Level::Error,
                "A record starts with %, its length, type and checksum",
            );
            continue;
        }
        let said = line
            .get(1..3)
            .and_then(|s| usize::from_str_radix(s, 16).ok());
        if said != Some(b.len() - 1) {
            let message = format!("The record has {:02X} characters after the %", b.len() - 1);
            a.diag(r.start + 1..r.start + 3, Level::Error, message);
            continue;
        }
        let sum: u32 = b[1..4]
            .iter()
            .chain(&b[6..])
            .filter_map(|c| tek_value(*c))
            .sum();
        let right = sum as u8;
        if line.get(4..6).and_then(|s| u8::from_str_radix(s, 16).ok()) != Some(right) {
            checksum(a, r.start + 4..r.start + 6, right);
        }
    }
}

pub fn tehex_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let r = a.line(a.line_of(at));
    let line = a.text[r.clone()].trim();
    let kind = *line.strip_prefix('%')?.as_bytes().get(2)?;
    if kind == b'3' {
        return hint(r, "Symbols of a section");
    }
    let len = match line.get(6..7)?.chars().next()?.to_digit(16)? as usize {
        0 => 16,
        n => n,
    };
    let address = u64::from_str_radix(line.get(7..7 + len)?, 16).ok()?;
    let text = match kind {
        b'6' => {
            let data = hex_bytes(line.get(7 + len..)?)?;
            format!(
                "Data: {} bytes from address 0x{address:08X}\n{}",
                data.len(),
                printable(&data)
            )
        }
        b'8' => format!("End of the file, start address 0x{address:08X}"),
        _ => return None,
    };
    hint(r, text)
}

// ----- ANSI escape sequences ---------------------------------------------

pub fn escape_hover(a: &Analysis, at: usize) -> Option<Hint> {
    let (r, c) = on_line(a, regex!(r"\x1b\[([0-9;:?]*)([A-Za-z])"), at)?;
    let args: Vec<u32> = c[1]
        .split([';', ':'])
        .map(|n| n.trim_start_matches('?').parse().unwrap_or(0))
        .collect();
    let n = args[0].max(1);
    let text = match &c[2] {
        "m" => sgr(&args),
        "A" => format!("Moves the cursor up {n}"),
        "B" => format!("Moves the cursor down {n}"),
        "C" => format!("Moves the cursor right {n}"),
        "D" => format!("Moves the cursor left {n}"),
        "H" | "f" => format!(
            "Moves the cursor to line {n}, column {}",
            args.get(1).copied().unwrap_or(1).max(1)
        ),
        "J" => match args[0] {
            0 => "Clears from the cursor to the end of the screen",
            1 => "Clears from the start of the screen to the cursor",
            _ => "Clears the screen",
        }
        .into(),
        "K" => match args[0] {
            0 => "Clears from the cursor to the end of the line",
            1 => "Clears from the start of the line to the cursor",
            _ => "Clears the line",
        }
        .into(),
        "s" => "Saves the cursor position".into(),
        "u" => "Goes back to the saved cursor position".into(),
        "h" if c[1].starts_with("?25") => "Shows the cursor".into(),
        "l" if c[1].starts_with("?25") => "Hides the cursor".into(),
        _ => return None,
    };
    hint(r, text)
}

fn sgr(args: &[u32]) -> String {
    const COLORS: [&str; 8] = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let n = args[i];
        out.push(match n {
            0 => "all attributes off".to_string(),
            1 => "bold".into(),
            2 => "faint".into(),
            3 => "italic".into(),
            4 => "underlined".into(),
            5 | 6 => "blinking".into(),
            7 => "colours swapped".into(),
            8 => "hidden".into(),
            9 => "struck through".into(),
            22 => "bold and faint off".into(),
            23 => "italic off".into(),
            24 => "underline off".into(),
            25 => "blinking off".into(),
            27 => "colours not swapped".into(),
            28 => "hidden off".into(),
            29 => "strike-through off".into(),
            30..=37 => format!("{} text", COLORS[n as usize - 30]),
            40..=47 => format!("{} background", COLORS[n as usize - 40]),
            90..=97 => format!("bright {} text", COLORS[n as usize - 90]),
            100..=107 => format!("bright {} background", COLORS[n as usize - 100]),
            39 => "default text colour".into(),
            49 => "default background".into(),
            38 | 48 => {
                let what = if n == 38 { "text" } else { "background" };
                match args.get(i + 1) {
                    Some(5) => {
                        i += 2;
                        format!("{what} colour {}", args.get(i).unwrap_or(&0))
                    }
                    Some(2) => {
                        let c = |k: usize| args.get(i + k).copied().unwrap_or(0);
                        let s = format!("{what} colour #{:02X}{:02X}{:02X}", c(2), c(3), c(4));
                        i += 4;
                        s
                    }
                    _ => what.into(),
                }
            }
            n => format!("attribute {n}"),
        });
        i += 1;
    }
    let s = out.join(", ");
    s[..1].to_uppercase() + &s[1..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_values() {
        assert_eq!(
            registry_value("dword:0000000a").unwrap(),
            "REG_DWORD: 10 (0x0000000a)"
        );
        assert!(registry_value("dword:xyz").is_err());
        assert_eq!(
            registry_value("hex(2):25,00,41,00,00,00").unwrap(),
            "REG_EXPAND_SZ: \"%A\""
        );
        assert!(registry_value("hex:1,2,zz").is_err());
        assert!(registry_value(r#""C:\\Windows""#).is_ok());
        assert!(registry_value(r#""C:\Windows""#).is_err());
        assert!(registry_value("yes").is_err());
    }

    #[test]
    fn cron_in_words() {
        let t = |s: &str| cron_text(&s.split(' ').collect::<Vec<_>>());
        assert_eq!(t("30 9 * * 1-5"), "At 09:30, on Monday to Friday");
        assert_eq!(t("*/10 * * * *"), "Every 10 minutes");
        assert_eq!(t("0 0 1 1 *"), "At 00:00, day 1 of the month, in January");
    }

    #[test]
    fn colours() {
        assert_eq!(sgr(&[1, 31]), "Bold, red text");
        assert_eq!(sgr(&[38, 5, 208, 4]), "Text colour 208, underlined");
    }
}
