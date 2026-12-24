//! Low-level debugging: data breakpoints (pause when a value changes),
//! the memory of the program and its machine code.
//!
//! gdb's adapter has no data breakpoints of its own, but its console takes
//! gdb's commands, so there `watch` sets them.

use super::{evaluate, Connection, Frame, Paths, Update};
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::PathBuf;

/// What a data breakpoint stops on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    Write,
    Read,
    ReadWrite,
}

impl Access {
    /// Its name in the protocol.
    fn id(self) -> &'static str {
        match self {
            Access::Write => "write",
            Access::Read => "read",
            Access::ReadWrite => "readWrite",
        }
    }
}

/// A data breakpoint, as the UI shows it. It lasts as long as the session:
/// the next one has its values elsewhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataBreakpoint {
    pub key: u64,
    pub name: String,
    pub access: Access,
    pub verified: bool,
    /// Why it is not set.
    pub message: Option<String>,
}

/// A value to stop on.
#[derive(Debug, Clone, Default)]
pub struct DataTarget {
    /// The reference of the scope or variable it is in; None for an
    /// expression.
    pub container: Option<i64>,
    pub name: String,
    /// The expression that reads it.
    pub expression: Option<String>,
}

/// Bytes of the program; None for those that cannot be read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Memory {
    /// What was asked for ([`super::Command::Memory`]).
    pub at: String,
    pub offset: i64,
    /// The adapter's reference for `at`.
    pub reference: String,
    /// The address of the first byte.
    pub address: u64,
    pub bytes: Vec<Option<u8>>,
}

/// A machine instruction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Instruction {
    pub address: u64,
    /// In hex, separated by spaces.
    pub bytes: String,
    pub text: String,
    /// The function or label that starts here.
    pub symbol: Option<String>,
    pub path: Option<PathBuf>,
    /// 1-based; 0 when it is of no line.
    pub line: usize,
}

/// Reads an address: hex with `0x`, or decimal.
pub fn parse_address(text: &str) -> Option<u64> {
    let t = text.trim();
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => t.parse().ok(),
    }
}

/// The first `0x` number in a text, as in `(int *) 0x7ffe10 <x>`.
fn address_in(text: &str) -> Option<u64> {
    let rest = &text[text.find("0x")? + 2..];
    let end = rest
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(rest.len());
    u64::from_str_radix(&rest[..end], 16).ok()
}

fn moved(address: u64, by: i64) -> u64 {
    address.saturating_add_signed(by)
}

// ---- data breakpoints --------------------------------------------------------

struct Watched {
    shown: DataBreakpoint,
    /// `dataId` of the protocol; empty for gdb.
    data_id: String,
    /// The adapter's id of the breakpoint.
    id: Option<i64>,
    expression: Option<String>,
    /// The function the expression is of, and its last known value.
    function: String,
    value: Option<String>,
}

/// The data breakpoints of a session.
#[derive(Default)]
pub(super) struct DataBreakpoints {
    list: Vec<Watched>,
    last_key: u64,
}

/// The value of an expression in the frame of `function`, else in the
/// first one.
fn value_in(conn: &Connection, expr: &str, function: &str, frames: &[Frame]) -> Option<String> {
    let frame = frames
        .iter()
        .find(|f| f.name == function)
        .or(frames.first())?;
    let body = evaluate(conn, expr, Some(frame.id), "watch").ok()?;
    Some(body["result"].as_str()?.to_string())
}

impl DataBreakpoints {
    pub fn update(&self) -> Update {
        Update::DataBreakpoints(self.list.iter().map(|w| w.shown.clone()).collect())
    }

    /// Sets one more.
    pub fn add(
        &mut self,
        conn: &Connection,
        gdb: bool,
        target: DataTarget,
        access: Access,
        frame: Option<i64>,
        frames: &[Frame],
    ) -> Result<(), String> {
        let function = frames
            .iter()
            .find(|f| Some(f.id) == frame)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        self.last_key += 1;
        let mut new = Watched {
            shown: DataBreakpoint {
                key: self.last_key,
                name: target.expression.clone().unwrap_or(target.name.clone()),
                access,
                verified: true,
                message: None,
            },
            data_id: String::new(),
            id: None,
            value: None,
            expression: target.expression.clone(),
            function,
        };
        if gdb {
            let expr = target.expression.ok_or("gdb has no expression for it")?;
            let command = match access {
                Access::Write => "watch",
                Access::Read => "rwatch",
                Access::ReadWrite => "awatch",
            };
            // -l: the place in memory, also once the function was left
            let body = evaluate(conn, &format!("{command} -l {expr}"), frame, "repl")?;
            let said = body["result"].as_str().unwrap_or("");
            // "Hardware watchpoint 2: -location count"
            let id = said
                .split_once("atchpoint ")
                .and_then(|(_, rest)| rest.split(':').next()?.trim().parse().ok());
            new.id = Some(id.ok_or_else(|| said.trim().to_string())?);
            self.list.push(new);
        } else {
            let mut args = json!({"name": target.name});
            match target.container {
                Some(c) => args["variablesReference"] = json!(c),
                None => {
                    if let Some(e) = &target.expression {
                        args["name"] = json!(e);
                    }
                }
            }
            if let Some(f) = frame {
                args["frameId"] = json!(f);
            }
            let body = conn.request("dataBreakpointInfo", args)?;
            let Some(id) = body["dataId"].as_str() else {
                let why = body["description"].as_str().unwrap_or("not possible");
                return Err(why.to_string());
            };
            if let Some(can) = body["accessTypes"].as_array() {
                if !can.is_empty() && !can.iter().any(|a| a == access.id()) {
                    return Err("the debug adapter cannot stop on that kind of access".into());
                }
            }
            new.data_id = id.to_string();
            self.list.push(new);
            if let Err(e) = self.set(conn) {
                self.list.pop();
                return Err(e);
            }
        }
        if let Some(w) = self.list.last_mut() {
            if let Some(e) = &w.expression {
                w.value = value_in(conn, e, &w.function, frames);
            }
        }
        Ok(())
    }

    /// Gives the adapter the whole list.
    fn set(&mut self, conn: &Connection) -> Result<(), String> {
        let list: Vec<Value> = self
            .list
            .iter()
            .map(|w| json!({"dataId": w.data_id, "accessType": w.shown.access.id()}))
            .collect();
        let body = conn.request("setDataBreakpoints", json!({"breakpoints": list}))?;
        let answers = body["breakpoints"].as_array().into_iter().flatten();
        for (w, b) in self.list.iter_mut().zip(answers) {
            w.id = b["id"].as_i64();
            w.shown.verified = b["verified"].as_bool().unwrap_or(false);
            w.shown.message = b["message"].as_str().map(str::to_string);
        }
        Ok(())
    }

    pub fn remove(&mut self, conn: &Connection, gdb: bool, key: u64) -> Result<(), String> {
        let Some(i) = self.list.iter().position(|w| w.shown.key == key) else {
            return Ok(());
        };
        if gdb {
            if let Some(id) = self.list[i].id {
                evaluate(conn, &format!("delete {id}"), None, "repl")?;
            }
            self.list.remove(i);
            return Ok(());
        }
        let was = self.list.remove(i);
        let r = self.set(conn);
        if r.is_err() {
            self.list.insert(i, was);
        }
        r
    }

    /// The adapter took breakpoint `id` away. Whether it was one of these.
    pub fn removed(&mut self, id: Option<i64>) -> bool {
        let before = self.list.len();
        self.list.retain(|w| id.is_none() || w.id != id);
        self.list.len() != before
    }

    /// Reads the values again, after one was changed by hand.
    pub fn read_again(&mut self, conn: &Connection, frames: &[Frame]) {
        for w in &mut self.list {
            if let Some(e) = &w.expression {
                w.value = value_in(conn, e, &w.function, frames).or(w.value.take());
            }
        }
    }

    /// What a stop says of these: `count: 3 → 4`. None when it is not of
    /// one of them.
    pub fn stopped(
        &mut self,
        conn: &Connection,
        reason: &str,
        event: &Value,
        frames: &[Frame],
    ) -> Option<String> {
        if self.list.is_empty() {
            return None;
        }
        let ids: Vec<i64> = event["hitBreakpointIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect();
        let named = self
            .list
            .iter()
            .any(|w| w.id.is_some_and(|id| ids.contains(&id)));
        if !named && !matches!(reason, "data breakpoint" | "watchpoint") {
            return None;
        }
        let mut out = Vec::new();
        for w in &mut self.list {
            if named && !w.id.is_some_and(|id| ids.contains(&id)) {
                continue;
            }
            let now = w
                .expression
                .as_ref()
                .and_then(|e| value_in(conn, e, &w.function, frames));
            let name = &w.shown.name;
            match (&w.value, &now) {
                (Some(a), Some(b)) if a != b => out.push(format!("{name}: {a} → {b}")),
                // not known which: only those that changed
                _ if !named => {}
                (_, Some(b)) => out.push(format!("{name}: {b}")),
                _ => out.push(name.clone()),
            }
            w.value = now.or(w.value.take());
        }
        if out.is_empty() {
            let said = event["text"].as_str().or(event["description"].as_str());
            return said.map(str::to_string);
        }
        Some(out.join(", "))
    }
}

// ---- memory ------------------------------------------------------------------

/// The adapter's reference for an address or an expression: a pointer's
/// target, or the place of any other value.
pub(super) fn resolve(conn: &Connection, at: &str, frame: Option<i64>) -> Result<String, String> {
    if let Some(a) = parse_address(at) {
        return Ok(format!("{a:#x}"));
    }
    let reference = |b: &Value| {
        b["memoryReference"]
            .as_str()
            .filter(|r| !r.is_empty())
            .map(str::to_string)
    };
    let body = evaluate(conn, at, frame, "watch")?;
    if let Some(r) = reference(&body) {
        return Ok(r);
    }
    let said = |b: &Value| b["result"].as_str().unwrap_or("").to_string();
    // a register is nowhere in memory: its value is the address
    if !at.trim_start().starts_with('$') {
        if let Ok(b) = evaluate(conn, &format!("&({at})"), frame, "watch") {
            if let Some(r) = reference(&b).or(address_in(&said(&b)).map(|a| format!("{a:#x}"))) {
                return Ok(r);
            }
        }
    }
    let value = said(&body);
    address_in(&value)
        .or(parse_address(&value))
        .map(|a| format!("{a:#x}"))
        .ok_or_else(|| format!("{at} is not in memory"))
}

/// One `readMemory` request: the address of its first byte and the bytes.
fn read(
    conn: &Connection,
    reference: &str,
    offset: i64,
    count: usize,
) -> Result<(u64, Vec<u8>), String> {
    let body = conn.request(
        "readMemory",
        json!({"memoryReference": reference, "offset": offset, "count": count}),
    )?;
    let address = body["address"]
        .as_str()
        .and_then(parse_address)
        .or(parse_address(reference).map(|a| moved(a, offset)))
        .ok_or("the debug adapter gave no address")?;
    let mut bytes = base64::engine::general_purpose::STANDARD
        .decode(body["data"].as_str().unwrap_or(""))
        .map_err(|e| e.to_string())?;
    bytes.truncate(count);
    Ok((address, bytes))
}

/// Memory is mapped by pages of at least this size.
const PAGE: u64 = 4096;

pub(super) fn read_memory(
    conn: &Connection,
    at: &str,
    reference: String,
    offset: i64,
    count: usize,
) -> Result<Memory, String> {
    let known = parse_address(&reference);
    let (address, mut bytes) = match read(conn, &reference, offset, count) {
        Ok((a, b)) => (a, b.into_iter().map(Some).collect::<Vec<_>>()),
        // without an address there are no pages to try
        Err(e) if known.is_none() => return Err(e),
        Err(_) => (moved(known.unwrap_or(0), offset), Vec::new()),
    };
    // some adapters read all or nothing: the rest is read page by page
    while known.is_some() && bytes.len() < count {
        let done = bytes.len();
        let from = address.saturating_add(done as u64);
        let part = ((PAGE - from % PAGE) as usize).min(count - done);
        // all of it was one page, which was tried
        if done > 0 || part < count {
            if let Ok((_, b)) = read(conn, &format!("{from:#x}"), 0, part) {
                bytes.extend(b.into_iter().map(Some));
            }
        }
        bytes.resize(done + part, None);
    }
    bytes.resize(count, None);
    Ok(Memory {
        at: at.to_string(),
        offset,
        reference,
        address,
        bytes,
    })
}

pub(super) fn write_memory(conn: &Connection, address: u64, bytes: &[u8]) -> Result<(), String> {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let args = json!({"memoryReference": format!("{address:#x}"), "offset": 0, "data": data});
    conn.request("writeMemory", args).map(drop)
}

// ---- machine code ------------------------------------------------------------

/// `554889e5` or `55 48 89 e5` as the latter.
fn spaced(bytes: &str) -> String {
    let digits: Vec<char> = bytes.chars().filter(|c| !c.is_whitespace()).collect();
    digits
        .chunks(2)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

fn instructions(body: &Value, paths: &Paths) -> Vec<Instruction> {
    let mut path: Option<PathBuf> = None;
    let mut out = Vec::new();
    for i in body["instructions"].as_array().into_iter().flatten() {
        // the file is given when it is another one than before
        if let Some(p) = i.pointer("/location/path").and_then(Value::as_str) {
            path = Some(paths.here(p));
        }
        let Some(address) = i["address"].as_str().and_then(parse_address) else {
            continue;
        };
        // what fills the list up where there is no code
        if i["presentationHint"] == "invalid" {
            continue;
        }
        let line = i["line"].as_u64().unwrap_or(0) as usize;
        out.push(Instruction {
            address,
            bytes: spaced(i["instructionBytes"].as_str().unwrap_or("")),
            text: i["instruction"].as_str().unwrap_or("").trim().to_string(),
            symbol: i["symbol"].as_str().map(str::to_string),
            path: path.clone().filter(|_| line > 0),
            line,
        });
    }
    out
}

/// The instructions around an address: about `before` below it, and `after`
/// from it on. Fewer when the adapter cannot tell where those below begin.
pub(super) fn disassemble(
    conn: &Connection,
    paths: &Paths,
    gdb: bool,
    address: u64,
    before: usize,
    after: usize,
) -> Result<Vec<Instruction>, String> {
    let ask = |from: u64, offset: i64, count: usize| {
        conn.request(
            "disassemble",
            json!({"memoryReference": format!("{from:#x}"), "offset": 0,
                   "instructionOffset": offset, "instructionCount": count,
                   "resolveSymbols": true}),
        )
        .map(|b| instructions(&b, paths))
    };
    // instructions differ in length: a list that was begun at a wrong
    // place does not have the one asked for
    let fits = |list: &[Instruction]| match after {
        0 => list.iter().any(|i| i.address < address),
        _ => list.iter().any(|i| i.address == address),
    };
    if before > 0 && gdb {
        // gdb reads forward only: from the start of the function
        let probe = address.saturating_sub((after == 0) as u64);
        let said = evaluate(conn, &format!("info symbol {probe:#x}"), None, "repl")
            .map(|b| b["result"].as_str().unwrap_or("").to_string())
            .unwrap_or_default();
        if let Some(into) = symbol_offset(&said).filter(|o| *o <= PAGE) {
            let start = probe - into.min(probe);
            let count = (address - start) as usize / 2 + after + 1;
            if let Ok(mut list) = ask(start, 0, count) {
                if fits(&list) {
                    let at = list.partition_point(|i| i.address < address);
                    list.truncate(at + after);
                    list.drain(..at.saturating_sub(before));
                    return Ok(list);
                }
            }
        }
    } else if before > 0 {
        if let Ok(mut list) = ask(address, -(before as i64), before + after) {
            if fits(&list) {
                if after == 0 {
                    list.retain(|i| i.address < address);
                }
                return Ok(list);
            }
        }
    }
    if after == 0 {
        return Ok(Vec::new());
    }
    // near the end of the code a long list fails as a whole
    let mut count = after;
    loop {
        match ask(address, 0, count) {
            Err(_) if count > 4 => count /= 4,
            r => return r,
        }
    }
}

/// How far into a function gdb says an address is: `main + 22 in section
/// .text`, or `main in section .text` at its start.
fn symbol_offset(said: &str) -> Option<u64> {
    let (name, _) = said.split_once(" in section ")?;
    match name.rsplit_once(" + ") {
        Some((_, n)) => n.trim().parse().ok(),
        None => Some(0),
    }
}

/// Sets the breakpoints on instructions; which of them are set.
pub(super) fn set_instruction_breakpoints(
    conn: &Connection,
    list: &[u64],
) -> Result<Vec<(u64, bool)>, String> {
    let bps: Vec<Value> = list
        .iter()
        .map(|a| json!({"instructionReference": format!("{a:#x}")}))
        .collect();
    let body = conn.request("setInstructionBreakpoints", json!({"breakpoints": bps}))?;
    let answers = body["breakpoints"].as_array().cloned().unwrap_or_default();
    Ok(list
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let ok = answers.get(i).and_then(|b| b["verified"].as_bool());
            (*a, ok.unwrap_or(false))
        })
        .collect())
}
