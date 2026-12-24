//! Results as text: CSV, TSV, JSON, Markdown and SQL INSERT statements.

use crate::{sql, Kind, ResultSet, Value};
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Tsv,
    Json,
    Markdown,
    Insert,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Csv,
        Format::Tsv,
        Format::Json,
        Format::Markdown,
        Format::Insert,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Format::Csv => "CSV",
            Format::Tsv => "TSV",
            Format::Json => "JSON",
            Format::Markdown => "Markdown table",
            Format::Insert => "SQL INSERT statements",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Tsv => "tsv",
            Format::Json => "json",
            Format::Markdown => "md",
            Format::Insert => "sql",
        }
    }
}

/// `rows` of a result (indices into it, in the order to write them).
/// `table` names the table of INSERT statements, already quoted.
pub fn export(
    set: &ResultSet,
    rows: &[usize],
    format: Format,
    kind: Kind,
    table: Option<&str>,
) -> String {
    let rows = rows.iter().filter_map(|r| set.rows.get(*r));
    let mut out = String::new();
    match format {
        Format::Csv | Format::Tsv => {
            let delim = if format == Format::Csv { ',' } else { '\t' };
            let mut line = |cells: Vec<String>| {
                out.push_str(&cells.join(&delim.to_string()));
                out.push('\n');
            };
            line(set.columns.iter().map(|c| field(&c.name, delim)).collect());
            for row in rows {
                line(
                    row.iter()
                        .map(|v| match v {
                            Value::Null => String::new(),
                            // so that it reads back as text, not as NULL
                            Value::Text(t) if t.is_empty() => "\"\"".into(),
                            v => field(&v.to_string(), delim),
                        })
                        .collect(),
                );
            }
        }
        Format::Json => {
            let names: Vec<String> = unique_names(set)
                .iter()
                .map(|n| serde_json::Value::from(n.as_str()).to_string())
                .collect();
            out.push('[');
            for (i, row) in rows.enumerate() {
                out.push_str(if i == 0 { "\n  {" } else { ",\n  {" });
                for (j, (name, v)) in names.iter().zip(row).enumerate() {
                    let comma = if j == 0 { "" } else { ", " };
                    let _ = write!(out, "{comma}{name}: {}", json(v));
                }
                out.push('}');
            }
            out.push_str("\n]\n");
        }
        Format::Markdown => {
            let cell = |s: &str| {
                s.replace('\\', "\\\\")
                    .replace('|', "\\|")
                    .replace("\r\n", "<br>")
                    .replace(['\n', '\r'], "<br>")
            };
            for c in &set.columns {
                let _ = write!(out, "| {} ", cell(&c.name));
            }
            out.push_str("|\n");
            for c in &set.columns {
                out.push_str(if c.numeric { "| ---: " } else { "| --- " });
            }
            out.push_str("|\n");
            for row in rows {
                for v in row {
                    let _ = write!(out, "| {} ", cell(&v.to_string()));
                }
                out.push_str("|\n");
            }
        }
        Format::Insert => {
            let names: Vec<String> = set
                .columns
                .iter()
                .map(|c| sql::quote_name(&c.name, kind))
                .collect();
            let head = format!(
                "INSERT INTO {} ({}) VALUES (",
                table.unwrap_or("table_name"),
                names.join(", ")
            );
            for row in rows {
                let values: Vec<String> = row.iter().map(|v| literal(v, kind)).collect();
                let _ = writeln!(out, "{head}{});", values.join(", "));
            }
        }
    }
    out
}

fn field(v: &str, delim: char) -> String {
    if v.contains([delim, '"', '\n', '\r']) || v.starts_with(' ') || v.ends_with(' ') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// The column names, a repeated one numbered: a JSON object has each once.
fn unique_names(set: &ResultSet) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in &set.columns {
        let mut name = c.name.clone();
        let mut n = 2;
        while out.contains(&name) {
            name = format!("{}_{n}", c.name);
            n += 1;
        }
        out.push(name);
    }
    out
}

fn json(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Real(f) if f.is_finite() => serde_json::Value::from(*f).to_string(),
        // digits past what a double holds are kept
        Value::Number(n) if serde_json::from_str::<serde_json::Number>(n).is_ok() => n.clone(),
        v => serde_json::Value::from(v.to_string()).to_string(),
    }
}

/// A value as SQL writes it.
pub fn literal(v: &Value, kind: Kind) -> String {
    match v {
        Value::Null => "NULL".into(),
        Value::Bool(b) if kind == Kind::Postgres => b.to_string(),
        Value::Bool(b) => u8::from(*b).to_string(),
        Value::Int(i) => i.to_string(),
        Value::Real(f) if f.is_finite() => format!("{f:?}"),
        Value::Real(f) if kind == Kind::Sqlite && f.is_infinite() => {
            if *f > 0.0 { "9e999" } else { "-9e999" }.into()
        }
        Value::Number(n) if n.parse::<f64>().is_ok_and(f64::is_finite) => n.clone(),
        Value::Blob(b) if kind == Kind::Postgres => format!("'\\x{}'", hex(b)),
        Value::Blob(b) if kind == Kind::MsSql => format!("0x{}", hex(b)),
        Value::Blob(b) => format!("X'{}'", hex(b)),
        v => sql::quote_text(&v.to_string(), kind),
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;

    fn set() -> ResultSet {
        ResultSet {
            columns: vec![
                Column::new("id", "INTEGER", true),
                Column::new("a|b", "TEXT", false),
                Column::new("id", "BLOB", false),
            ],
            rows: vec![
                vec![
                    Value::Int(1),
                    Value::Text("x, \"y\"\n'z'\\".into()),
                    Value::Null,
                ],
                vec![
                    Value::Number("12345678901234567890.5".into()),
                    Value::Text(String::new()),
                    Value::Blob(vec![1, 0xAB]),
                ],
            ],
            ..Default::default()
        }
    }

    #[test]
    fn writes_every_format() {
        let s = set();
        let e = |f, k| export(&s, &[0, 1], f, k, Some("t"));
        assert_eq!(
            e(Format::Csv, Kind::Sqlite),
            "id,a|b,id\n1,\"x, \"\"y\"\"\n'z'\\\",\n12345678901234567890.5,\"\",0x01ab\n"
        );
        let j = e(Format::Json, Kind::Sqlite);
        assert!(j.contains("12345678901234567890.5"), "{j}");
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v[0]["a|b"], "x, \"y\"\n'z'\\");
        assert_eq!(v[1]["id_2"], "0x01ab");
        assert!(v[0]["id_2"].is_null());
        assert_eq!(
            e(Format::Markdown, Kind::Sqlite).lines().next(),
            Some("| id | a\\|b | id |")
        );
        assert_eq!(e(Format::Markdown, Kind::Sqlite).lines().count(), 4);
        assert_eq!(
            export(&s, &[0], Format::Insert, Kind::MySql, Some("t")),
            "INSERT INTO t (`id`, `a|b`, `id`) VALUES (1, 'x, \"y\"\n''z''\\\\', NULL);\n"
        );
        assert!(e(Format::Insert, Kind::Postgres).contains("'\\x01ab'"));
        // only the rows asked for, in their order
        assert_eq!(
            export(&s, &[1, 0, 9], Format::Tsv, Kind::Sqlite, None)
                .lines()
                .nth(1)
                .unwrap()
                .split('\t')
                .next(),
            Some("12345678901234567890.5")
        );
    }

    #[test]
    fn numbers_as_literals() {
        assert_eq!(literal(&Value::Real(1.0), Kind::Sqlite), "1.0");
        assert_eq!(literal(&Value::Real(f64::INFINITY), Kind::Sqlite), "9e999");
        assert_eq!(
            literal(&Value::Number("NaN".into()), Kind::Postgres),
            "'NaN'"
        );
        assert_eq!(literal(&Value::Bool(true), Kind::MySql), "1");
    }
}
