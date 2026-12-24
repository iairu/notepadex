//! A sheet as texts.

use crate::package::{archive, child, children, part, string_of, xml, Book};
use crate::{formula, value, At, Formula, Grid, Kind, Outcome, MAX_COLS, MAX_ROWS};
use roxmltree::Node;
use std::collections::HashMap;

/// Rows are filled up to the same length unless there are more cells.
const FILLED: usize = 5_000_000;

/// The cells of a row with their columns.
pub(crate) fn cells<'a, 'i: 'a>(
    row: Node<'a, 'i>,
) -> impl Iterator<Item = (usize, Node<'a, 'i>)> + 'a {
    let mut next = 0;
    children(row, "c").map(move |c| {
        let col = c.attribute("r").and_then(crate::parse_cell).map(|at| at.1);
        let col = col.unwrap_or(next);
        next = col + 1;
        (col, c)
    })
}

/// The rows of a sheet with their numbers.
pub(crate) fn rows<'a, 'i: 'a>(
    data: Node<'a, 'i>,
) -> impl Iterator<Item = (usize, Node<'a, 'i>)> + 'a {
    let mut next = 0;
    children(data, "row").map(move |r| {
        let n = r.attribute("r").and_then(|v| v.parse::<usize>().ok());
        let row = n.and_then(|n| n.checked_sub(1)).unwrap_or(next);
        next = row + 1;
        (row, r)
    })
}

/// The formulas that several cells share: the text and where it is written.
pub(crate) type Shared = HashMap<String, (At, String)>;

pub(crate) fn shared(data: Node<'_, '_>) -> Shared {
    let mut out = Shared::new();
    for (r, row) in rows(data) {
        for (c, cell) in cells(row) {
            let Some(f) = child(cell, "f").filter(|f| f.attribute("t") == Some("shared")) else {
                continue;
            };
            let text = f.text().unwrap_or("");
            if let Some(si) = f.attribute("si").filter(|_| !text.is_empty()) {
                out.entry(si.to_string())
                    .or_insert_with(|| ((r, c), text.to_string()));
            }
        }
    }
    out
}

/// The formula of a cell as the file would write it for that cell alone.
pub(crate) fn formula_of(f: Node<'_, '_>, at: At, shared: &Shared) -> Option<String> {
    let text = f.text().unwrap_or("");
    if !text.is_empty() {
        return Some(text.to_string());
    }
    let (from, text) = shared.get(f.attribute("si")?)?;
    let down = at.0 as isize - from.0 as isize;
    let right = at.1 as isize - from.1 as isize;
    formula::shifted(text, down, right)
}

impl Book {
    pub(crate) fn style_of(&self, cell: Node<'_, '_>) -> usize {
        let s = cell.attribute("s").and_then(|s| s.parse().ok());
        s.unwrap_or(0)
    }

    /// What a cell (or the result of its formula) shows.
    fn shown(&self, cell: Node<'_, '_>, kind: Kind) -> Option<Outcome> {
        let text = |text: String| Outcome { text, number: None };
        let v = child(cell, "v").and_then(|v| v.text());
        Some(match cell.attribute("t").unwrap_or("n") {
            "inlineStr" => text(string_of(child(cell, "is")?)),
            "s" => text(self.texts.get(v?.trim().parse::<usize>().ok()?)?.clone()),
            "str" => text(value::unescape(v?)),
            "b" => text(if v?.trim() == "1" { "TRUE" } else { "FALSE" }.into()),
            "e" => text(v?.to_string()),
            "d" => text(v?.replace('T', " ")),
            _ => match v?.trim().parse::<f64>() {
                Ok(n) => Outcome {
                    text: value::show(n, kind, self.date1904),
                    number: Some(n),
                },
                Err(_) => text(v?.to_string()),
            },
        })
    }

    /// The cells of a sheet.
    pub fn read(&self, sheet: usize) -> Result<Grid, String> {
        let name = self.sheets().get(sheet).and_then(|s| s.part.as_deref());
        let name = name.ok_or("the workbook has no such sheet")?;
        let mut zip = archive(&self.bytes)?;
        let text = part(&mut zip, name)?.ok_or("the workbook is damaged (a sheet is missing)")?;
        let doc = xml(&text)?;
        let mut out = Grid::default();
        let Some(data) = child(doc.root_element(), "sheetData") else {
            return Ok(out);
        };
        let shared = shared(data);
        let mut width = 0;
        for (r, row) in rows(data) {
            if r >= MAX_ROWS {
                break;
            }
            for (c, cell) in cells(row) {
                if c >= MAX_COLS {
                    break;
                }
                let kind = self.styles.kind(self.style_of(cell));
                let result = self.shown(cell, kind);
                let f = child(cell, "f")
                    .filter(|f| f.attribute("t") != Some("dataTable"))
                    .and_then(|f| formula_of(f, (r, c), &shared));
                let text = match f {
                    Some(f) => {
                        out.formulas.insert((r, c), Formula { result, kind });
                        format!("={}", formula::from_excel(&f))
                    }
                    None => match result {
                        Some(o) if !o.text.is_empty() => o.text,
                        _ => continue,
                    },
                };
                if out.rows.len() <= r {
                    out.rows.resize(r + 1, Vec::new());
                }
                let line = &mut out.rows[r];
                if line.len() <= c {
                    line.resize(c + 1, String::new());
                }
                line[c] = text;
                width = width.max(c + 1);
            }
        }
        if out.rows.len().saturating_mul(width) <= FILLED {
            for r in &mut out.rows {
                r.resize(width, String::new());
            }
        }
        Ok(out)
    }
}
