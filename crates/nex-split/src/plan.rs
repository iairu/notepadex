//! Which part each function and each piece of data goes to.

use crate::data::Uses;
use crate::module::Module;
use crate::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use wasmparser::Operator;

/// The size that parts are filled up to. Chrome compiles at most 8 MB while
/// the page waits, which happens when a tool is used before its part came.
pub const PART_LIMIT: usize = 3 << 20;
const HARD_LIMIT: usize = 8 << 20;

/// Data that no two parts share is kept with the app when it is shorter: its
/// address and length would take about as much room.
const SHORTEST: u32 = 48;

/// What several parts use. It is loaded before any other.
pub const SHARED: usize = 0;

pub struct Plan {
    /// For every function of the module (not the imported ones): its part,
    /// or none for the app itself.
    pub functions: Vec<Option<usize>>,
    pub parts: Vec<PartPlan>,
    /// The largest data that stays in the app, and why.
    pub kept: Vec<String>,
}

#[derive(Default)]
pub struct PartPlan {
    pub data: Vec<Range<u32>>,
    pub about: String,
}

/// Rust crates whose functions are written for whoever uses them.
const GENERIC: &[&str] = &[
    "core",
    "alloc",
    "std",
    "hashbrown",
    "smallvec",
    "indexmap",
    "serde",
    "serde_core",
    "serde_json",
    "once_cell",
    "arrayvec",
    "itertools",
    "either",
    "wasm_bindgen",
    "js_sys",
    "web_sys",
    "wasm_bindgen_futures",
    "rayon",
    "bytemuck",
    "dlmalloc",
    "memchr",
];

/// The tool a function belongs to, by its name: its crate, or its module in
/// NotepadEX's own crate. None for generic code that does not tell.
fn tool(name: &str) -> Option<String> {
    let shown = format!("{:#}", rustc_demangle::demangle(name));
    if shown == name {
        // a function of C
        return Some(match name {
            n if n.starts_with("tree_sitter_") => {
                n.split("_external_scanner").next().unwrap_or(n).to_string()
            }
            _ => "C".to_string(),
        });
    }
    let mut own = None;
    let mut rest = shown.as_str();
    while let Some(at) = rest.find("::") {
        let before = &rest[..at];
        let start = before
            .rfind(|c: char| !c.is_alphanumeric() && c != '_')
            .map_or(0, |i| i + 1);
        let krate = &before[start..];
        rest = &rest[at + 2..];
        // the first name of a path, not one in its middle
        let first = !before[..start].ends_with("::");
        if !first || krate.is_empty() || GENERIC.contains(&krate) {
            continue;
        }
        if krate != "notepadex" {
            return Some(own.unwrap_or_else(|| krate.to_string()));
        }
        let module: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        own = Some(format!("notepadex::{module}"));
        break;
    }
    own
}

/// The functions that `body` calls by name, and whether it does something
/// that only the app itself can (it changes a table, say).
fn calls(body: &wasmparser::FunctionBody) -> Result<(Vec<u32>, bool)> {
    let mut called = Vec::new();
    let mut bound = false;
    for op in body.get_operators_reader()? {
        match op? {
            Operator::Call { function_index } => called.push(function_index),
            Operator::RefFunc { .. }
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallIndirect { .. }
            | Operator::TableGet { .. }
            | Operator::TableSet { .. }
            | Operator::TableGrow { .. }
            | Operator::TableSize { .. }
            | Operator::TableFill { .. }
            | Operator::TableCopy { .. }
            | Operator::TableInit { .. }
            | Operator::ElemDrop { .. }
            | Operator::MemoryInit { .. }
            | Operator::DataDrop { .. } => bound = true,
            _ => {}
        }
    }
    Ok((called, bound))
}

#[derive(Clone, Copy)]
enum Why<'a> {
    Unknown,
    Function(&'a str),
    Piece(usize),
}

/// Who uses a piece of data.
#[derive(Clone, PartialEq, Default)]
struct Users {
    app: bool,
    tools: BTreeSet<usize>,
}

impl Users {
    /// Whether that changed anything.
    fn add(&mut self, other: &Users) -> bool {
        if self.app {
            return false;
        }
        if other.app {
            self.app = true;
            self.tools.clear();
            return true;
        }
        let before = self.tools.len();
        self.tools.extend(&other.tools);
        self.tools.len() != before
    }
}

/// `used` has a byte for every function of the module, not 0 when it ran
/// while the app started. Parts are filled up to `limit` bytes.
pub fn plan(app: &Module, used: &[u8], uses: &Uses, limit: usize) -> Result<Plan> {
    let count = app.bodies.len();
    if used.len() < count {
        return Err("the profile is of another app".into());
    }
    let first = app.imported_functions;
    let name = |i: usize| app.names.get(&((first + i) as u32)).copied().unwrap_or("");
    let size = |i: usize| (app.bodies[i].range().end - app.bodies[i].range().start) as usize;

    // ----- what stays in the app
    let mut called = Vec::with_capacity(count);
    let mut stays = Vec::with_capacity(count);
    for i in 0..count {
        let (to, bound) = calls(&app.bodies[i])?;
        // a call through a stub would take as much room as these
        let tiny = size(i) <= 24 && to.is_empty() && !uses.functions.contains_key(name(i));
        let start = app.start == Some((first + i) as u32);
        // Without a name it is not known which data it uses.
        stays.push(used[i] != 0 || bound || tiny || start || name(i).is_empty());
        called.push(to);
    }

    // ----- the tool of every other function
    let mut tools: Vec<String> = Vec::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut number = |tool: String| {
        *numbers.entry(tool.clone()).or_insert_with(|| {
            tools.push(tool);
            tools.len() - 1
        })
    };
    let mut of: Vec<Option<usize>> = (0..count)
        .map(|i| {
            (!stays[i])
                .then(|| tool(name(i)))
                .flatten()
                .map(&mut number)
        })
        .collect();
    // generic code goes to the tool that calls it most
    for _ in 0..8 {
        let mut votes: HashMap<usize, BTreeMap<usize, usize>> = HashMap::new();
        for i in 0..count {
            let Some(t) = of[i] else { continue };
            for &f in &called[i] {
                if let Some(j) = (f as usize).checked_sub(first) {
                    if !stays[j] && of[j].is_none() {
                        *votes.entry(j).or_default().entry(t).or_default() += 1;
                    }
                }
            }
        }
        if votes.is_empty() {
            break;
        }
        for (j, votes) in votes {
            of[j] = votes
                .into_iter()
                .max_by_key(|(t, n)| (*n, usize::MAX - t))
                .map(|(t, _)| t);
        }
    }
    let other = number("other".into());
    for i in 0..count {
        if !stays[i] && of[i].is_none() {
            of[i] = Some(other);
        }
    }

    // ----- who uses which data
    let mut by_name: HashMap<&str, Users> = HashMap::new();
    for i in 0..count {
        let users = by_name.entry(name(i)).or_default();
        match of[i] {
            Some(t) => users.add(&Users {
                app: false,
                tools: [t].into(),
            }),
            None => users.add(&Users {
                app: true,
                ..Default::default()
            }),
        };
    }
    let app_only = Users {
        app: true,
        ..Default::default()
    };
    let mut users = vec![Users::default(); uses.pieces.len()];
    // what keeps a piece in the app: a function, or another piece
    let mut why: Vec<Why> = vec![Why::Unknown; uses.pieces.len()];
    for (function, pieces) in &uses.functions {
        // One that is not in the app under its name counts as part of it: it
        // may have got another name.
        let by = by_name.get(function.as_str()).unwrap_or(&app_only);
        for &p in pieces {
            if users[p].add(by) && by.app {
                why[p] = Why::Function(function);
            }
        }
    }
    for &p in &uses.unknown {
        users[p].add(&app_only);
    }
    for (p, piece) in uses.pieces.iter().enumerate() {
        if !piece.constant {
            users[p].add(&app_only);
        }
    }
    let mut todo: Vec<usize> = (0..users.len()).collect();
    while let Some(p) = todo.pop() {
        let by = users[p].clone();
        for &to in &uses.pointers[p] {
            if users[to].add(&by) {
                if by.app {
                    why[to] = Why::Piece(p);
                }
                todo.push(to);
            }
        }
    }

    // ----- the parts: tools that call each other a lot go together
    let n = tools.len();
    let mut sizes = vec![0usize; n];
    for i in 0..count {
        if let Some(t) = of[i] {
            sizes[t] += size(i);
        }
    }
    for (p, by) in users.iter().enumerate() {
        if by.tools.len() == 1 {
            let at = &uses.pieces[p].at;
            sizes[*by.tools.first().unwrap()] += (at.end - at.start) as usize;
        }
    }
    let mut between = vec![vec![0f64; n]; n];
    for i in 0..count {
        let Some(a) = of[i] else { continue };
        for &f in &called[i] {
            let b = (f as usize).checked_sub(first).and_then(|j| of[j]);
            if let Some(b) = b.filter(|b| *b != a) {
                between[a][b] += 1.0;
                between[b][a] += 1.0;
            }
        }
    }
    let mut groups: Vec<Vec<usize>> = (0..n).map(|t| vec![t]).collect();
    loop {
        let mut best = None;
        for a in 0..n {
            for b in a + 1..n {
                if groups[a].is_empty() || groups[b].is_empty() || sizes[a] + sizes[b] > limit {
                    continue;
                }
                // unrelated small ones last, to have fewer parts
                let score = between[a][b] / (sizes[a].min(sizes[b]) as f64 + 10_000.0)
                    + 1.0 / (sizes[a] + sizes[b] + 1) as f64 * 1e-6;
                if best.is_none_or(|(s, _, _)| score > s) {
                    best = Some((score, a, b));
                }
            }
        }
        let Some((_, a, b)) = best else { break };
        let moved = std::mem::take(&mut groups[b]);
        groups[a].extend(moved);
        sizes[a] += sizes[b];
        for c in 0..n {
            let add = between[b][c];
            between[a][c] += add;
            between[c][a] += add;
        }
    }
    let groups: Vec<Vec<usize>> = groups.into_iter().filter(|g| !g.is_empty()).collect();
    let mut part_of = vec![0; n];
    let mut parts = vec![PartPlan {
        about: "shared data".into(),
        ..Default::default()
    }];
    for group in &groups {
        for &t in group {
            part_of[t] = parts.len();
        }
        parts.push(PartPlan {
            about: about(group, &tools),
            ..Default::default()
        });
    }

    // ----- the data of each part
    for (p, by) in users.iter().enumerate() {
        if by.app {
            continue;
        }
        let in_parts: BTreeSet<usize> = by.tools.iter().map(|t| part_of[*t]).collect();
        let part = match in_parts.len() {
            1 => *in_parts.first().unwrap(),
            _ => SHARED,
        };
        let at = uses.pieces[p].at.clone();
        match parts[part].data.last_mut() {
            // (a gap of a few bytes aligns the next piece)
            Some(last) if at.start - last.end < 16 && !kept_between(uses, last.end, p) => {
                last.end = at.end
            }
            _ => parts[part].data.push(at),
        }
    }
    for part in &mut parts {
        part.data.retain(|r| r.end - r.start >= SHORTEST);
    }

    let functions: Vec<Option<usize>> = of.iter().map(|t| t.map(|t| part_of[t])).collect();
    let mut bytes = vec![0usize; parts.len()];
    for (i, part) in functions.iter().enumerate() {
        if let Some(p) = part {
            bytes[*p] += size(i);
        }
    }
    for (p, part) in parts.iter().enumerate() {
        let data: usize = part.data.iter().map(|r| (r.end - r.start) as usize).sum();
        if bytes[p] + data > HARD_LIMIT {
            return Err(format!("the part with {} is over 8 MB", part.about).into());
        }
    }
    let kept = kept(uses, &users, &why);
    Ok(Plan {
        functions,
        parts,
        kept,
    })
}

/// The twenty largest pieces of data in the app, each with the way that leads
/// to it.
fn kept(uses: &Uses, users: &[Users], why: &[Why]) -> Vec<String> {
    let size = |p: usize| uses.pieces[p].at.end - uses.pieces[p].at.start;
    let mut largest: Vec<usize> = (0..users.len()).filter(|p| users[*p].app).collect();
    largest.sort_by_key(|p| std::cmp::Reverse(size(*p)));
    largest.truncate(20);
    let line = |&p: &usize| {
        let mut line = format!("{:>8} bytes  {}", size(p), uses.pieces[p].name);
        let mut at = p;
        // (data may point to itself in a circle)
        for _ in 0..6 {
            match why[at] {
                Why::Piece(from) => {
                    line += &format!(" < {}", uses.pieces[from].name);
                    at = from;
                }
                Why::Function(name) => {
                    line += &format!(" < {:#}", rustc_demangle::demangle(name));
                    break;
                }
                Why::Unknown => break,
            }
        }
        line
    };
    largest.iter().map(line).collect()
}

/// Whether some other piece lies between the address `from` and the piece `p`.
fn kept_between(uses: &Uses, from: u32, p: usize) -> bool {
    p.checked_sub(1)
        .is_some_and(|before| uses.pieces[before].at.end > from)
}

fn about(group: &[usize], tools: &[String]) -> String {
    let mut names: Vec<&str> = group.iter().map(|t| tools[*t].as_str()).collect();
    names.sort_unstable();
    names.join(" ")
}
