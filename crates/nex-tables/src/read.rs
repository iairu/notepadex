//! Takes the big tables out of a `parser.c` that `tree-sitter generate`
//! wrote.
//!
//! Such a file always has the same form, so this reads just that form: the
//! `enum` with the symbols' numbers, the `#define`s of the counts, and the
//! initializers of the five tables. Anything else is an error, which stops
//! the build. A test (`crates/nex-syntax/tests/packed.rs`) compares every
//! table with what the C compiler makes of it.

use std::collections::HashMap;
use std::ops::Range;

/// The tables, in the order in which the C code gets them.
pub const TABLES: [&str; 5] = [
    "ts_parse_table",
    "ts_small_parse_table",
    "ts_small_parse_table_map",
    "ts_lex_modes",
    "ts_primary_state_ids",
];

/// The fields of `TSLanguage` that point to [`TABLES`].
const FIELDS: [&str; 5] = [
    "parse_table",
    "small_parse_table",
    "small_parse_table_map",
    "lex_modes",
    "primary_state_ids",
];

/// A `parser.c` without its big tables, and those.
#[derive(Debug)]
pub struct Parser {
    /// The C code. Its `tree_sitter_<name>` takes an array of pointers to
    /// the tables.
    pub code: String,
    /// The name of its function: `tree_sitter_rust`.
    pub function: String,
    /// As [`TABLES`], as they are in memory on a little-endian computer. A
    /// table that the grammar does not have is empty.
    pub tables: Vec<Vec<u8>>,
}

/// Reads a `parser.c`.
pub fn parser(source: &str) -> Result<Parser, String> {
    let (function, _) = function_of(source).ok_or("no function that returns the language")?;
    let names = Names::read(source)?;
    let mut code = String::new();
    let mut rest = source;
    let mut tables = vec![Vec::new(); TABLES.len()];
    // the tables, in whatever order they come
    loop {
        let next = TABLES
            .iter()
            .enumerate()
            .filter_map(|(i, name)| Some((declaration(rest, name)?, i)))
            .min();
        let Some((at, i)) = next else { break };
        let head = rest[at..].find('{').ok_or("a table has no values")? + at;
        let end = rest[head..].find("\n};").ok_or("a table does not end")? + head;
        tables[i] = names
            .table(&rest[at..head], &rest[head + 1..end])
            .map_err(|e| format!("{}: {e}", TABLES[i]))?;
        code.push_str(&rest[..at]);
        rest = &rest[end + "\n};".len()..];
    }
    code.push_str(rest);

    replace(
        &mut code,
        "static const TSLanguage language",
        "static TSLanguage language",
    )?;
    let (_, parameters) = function_of(&code).ok_or("no function")?;
    code.replace_range(parameters, "const void *const *nex_tables");
    let mut set = String::new();
    for (i, field) in FIELDS.iter().enumerate() {
        let Some(at) = code.find(&format!("    .{field} = ")) else {
            if tables[i].is_empty() {
                continue;
            }
            return Err(format!("the language has no {field}"));
        };
        let end = code[at..].find('\n').ok_or("the language does not end")? + at;
        code.replace_range(at..=end, "");
        set.push_str(&format!("  language.{field} = nex_tables[{i}];\n"));
    }
    replace(
        &mut code,
        "  return &language;",
        &format!("{set}  return &language;"),
    )?;
    Ok(Parser {
        code,
        function: function.to_string(),
        tables,
    })
}

/// The name of the function that returns the language, and where its
/// parameters (none, or `void`) are.
fn function_of(source: &str) -> Option<(&str, Range<usize>)> {
    let head = &source[..source.find(" TSLanguage language = {")?];
    let (open, close) = (head.rfind('(')?, head.rfind(')')?);
    if !matches!(head.get(open + 1..close)?, "" | "void") {
        return None;
    }
    let before = |c: char| !(c.is_ascii_alphanumeric() || c == '_');
    let start = head[..open].rfind(before)? + 1;
    let name = Some(&head[start..open]).filter(|f| f.starts_with("tree_sitter_"))?;
    Some((name, open + 1..close))
}

/// Where the table `name` is declared.
fn declaration(source: &str, name: &str) -> Option<usize> {
    let at = source.find(&format!(" {name}["))?;
    let line = source[..at].rfind('\n').map_or(0, |n| n + 1);
    source[line..].starts_with("static const ").then_some(line)
}

fn replace(code: &mut String, from: &str, to: &str) -> Result<(), String> {
    let at = code.find(from).ok_or_else(|| format!("no `{from}`"))?;
    code.replace_range(at..at + from.len(), to);
    Ok(())
}

/// What the names in the tables stand for.
struct Names<'a>(HashMap<&'a str, u32>);

impl<'a> Names<'a> {
    fn read(source: &'a str) -> Result<Names<'a>, String> {
        let mut names = HashMap::from([
            ("ts_builtin_sym_end", 0),
            ("ts_builtin_sym_error", u16::MAX as u32),
            ("true", 1),
            ("false", 0),
        ]);
        for line in source.lines() {
            // enum ts_symbol_identifiers { ... `  sym_identifier = 1,`
            let define = line.strip_prefix("#define ");
            let pair = match define {
                Some(d) => d.split_once(' '),
                None => line
                    .strip_prefix("  ")
                    .and_then(|l| l.strip_suffix(','))
                    .and_then(|l| l.split_once(" = ")),
            };
            if let Some((name, value)) = pair {
                if let Ok(value) = value.trim().parse() {
                    names.entry(name).or_insert(value);
                }
            }
            if line.starts_with("static const ") && line.contains(" ts_parse_table[") {
                return Ok(Names(names));
            }
        }
        Err("no ts_parse_table".into())
    }

    /// A number, a name, or one of the macros of `parser.h` around them.
    fn value(&self, text: &str) -> Result<u32, String> {
        let text = text.trim();
        if text.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return text.parse().map_err(|_| format!("`{text}`"));
        }
        if let Some((name, inner)) = text.strip_suffix(')').and_then(|t| t.split_once('(')) {
            let id = self.value(inner)?;
            return match name {
                "STATE" | "ACTIONS" => Ok(id),
                "SMALL_STATE" => id
                    .checked_sub(self.value("LARGE_STATE_COUNT")?)
                    .ok_or_else(|| format!("`{text}`")),
                _ => Err(format!("`{text}`")),
            };
        }
        self.0.get(text).copied().ok_or_else(|| format!("`{text}`"))
    }

    fn table(&self, head: &str, body: &str) -> Result<Vec<u8>, String> {
        let lex_modes = head.contains(" ts_lex_modes[");
        let sizes: Vec<&str> = head
            .split('[')
            .skip(1)
            .filter_map(|s| Some(s.split_once(']')?.0))
            .collect();
        // `TSLexerMode` has a third number, which `TSLexMode` lacks
        let columns = match (lex_modes, &sizes[..]) {
            (true, _) if head.contains("TSLexerMode ") => 3,
            (true, _) => 2,
            (_, [_, columns]) => self.value(columns)? as usize,
            _ => 1,
        };
        let mut numbers = match sizes.first() {
            Some(rows) if !rows.is_empty() => vec![0; self.value(rows)? as usize * columns],
            _ => Vec::new(),
        };
        let wide = head.contains("uint32_t ");
        // Items are `[index] = value`, `value` or `{ items }`, at most two
        // levels deep.
        let mut row = 0;
        let mut at = 0;
        let mut inside = false;
        for item in Items(body) {
            match item {
                Item::Open(index) => {
                    if inside {
                        return Err("a row in a row".into());
                    }
                    inside = true;
                    if let Some(index) = index {
                        row = self.value(index)? as usize;
                    }
                    at = row * columns;
                }
                Item::Close => {
                    inside = false;
                    row += 1;
                }
                Item::Value(index, value) => {
                    if let Some(index) = index {
                        let index = match index {
                            ".lex_state" => 0,
                            ".external_lex_state" => 1,
                            ".reserved_word_set_id" => 2,
                            _ => self.value(index)? as usize,
                        };
                        at = if inside { row * columns + index } else { index };
                    }
                    if inside && at >= (row + 1) * columns {
                        return Err(format!("row {row} is too long"));
                    }
                    let value = match value {
                        // the lexer mode of a state that nothing is lexed in
                        "(TSStateId)(-1)" | "(TSStateId)(-1UL)" => u16::MAX as u32,
                        _ => self.value(value)?,
                    };
                    if !wide && value > u16::MAX as u32 {
                        return Err(format!("{value} is too big"));
                    }
                    if at >= numbers.len() {
                        if sizes.first().is_some_and(|s| !s.is_empty()) {
                            return Err(format!("no place for item {at}"));
                        }
                        numbers.resize(at + 1, 0);
                    }
                    numbers[at] = value;
                    at += 1;
                }
            }
        }
        Ok(if wide {
            numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
        } else {
            let short = numbers.iter().map(|n| *n as u16);
            short.flat_map(|n| n.to_le_bytes()).collect()
        })
    }
}

/// The parts of an initializer.
enum Item<'a> {
    /// `[index] = {`
    Open(Option<&'a str>),
    Close,
    /// `[index] = value,`
    Value(Option<&'a str>, &'a str),
}

struct Items<'a>(&'a str);

impl<'a> Iterator for Items<'a> {
    type Item = Item<'a>;

    fn next(&mut self) -> Option<Item<'a>> {
        let blank = |c: char| c.is_ascii_whitespace() || c == ',';
        self.0 = self.0.trim_start_matches(blank);
        if let Some(rest) = self.0.strip_prefix('}') {
            self.0 = rest;
            return Some(Item::Close);
        }
        let mut index = None;
        if self.0.starts_with(['[', '.']) {
            let (before, after) = self.0.split_once('=')?;
            let before = before.trim();
            index = Some(
                before
                    .strip_prefix('[')
                    .and_then(|b| b.strip_suffix(']'))
                    .unwrap_or(before),
            );
            self.0 = after.trim_start();
        }
        if let Some(rest) = self.0.strip_prefix('{') {
            self.0 = rest;
            return Some(Item::Open(index));
        }
        let end = self.0.find([',', '}']).unwrap_or(self.0.len());
        let value = self.0[..end].trim_end();
        self.0 = &self.0[end..];
        (!value.is_empty()).then_some(Item::Value(index, value))
    }
}
