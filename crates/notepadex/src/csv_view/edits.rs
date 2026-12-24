//! What the CSV table changes in the text of its document: only the fields
//! concerned, so that the rest of the file, its quotes, its spaces and its
//! line endings stay as they are.

use super::formula::{self, Change};
use super::{escape, Parsed};
use std::collections::BTreeMap;
use std::ops::Range;

/// Char ranges of the text, in order and apart, and what comes there.
pub type Edits = Vec<(Range<usize>, String)>;

/// A cell, by record and field.
pub type At = (usize, usize);

/// The table an edit is made in.
pub struct Source<'a> {
    pub parsed: &'a Parsed,
    pub delim: char,
    pub eol: &'a str,
    /// Decimals are written `2,5`.
    pub comma: bool,
}

/// Edits that touch are made one, for `Document::replace_many`.
fn tidy(mut edits: Edits) -> Edits {
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out: Edits = Vec::with_capacity(edits.len());
    for (r, text) in edits {
        match out.last_mut() {
            Some((last, before)) if r.start <= last.end => {
                last.end = last.end.max(r.end);
                before.push_str(&text);
            }
            _ => out.push((r, text)),
        }
    }
    out
}

/// `text` with `edits` made.
#[cfg(test)]
pub fn apply(text: &str, edits: &Edits) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    for (r, new) in edits {
        out.extend(&chars[at..r.start]);
        out.push_str(new);
        at = r.end;
    }
    out.extend(&chars[at..]);
    out
}

impl Source<'_> {
    fn records(&self) -> usize {
        self.parsed.records.len()
    }

    /// A record of `fields`, never a blank line: that would be no record.
    fn line(&self, fields: &[String]) -> String {
        match fields {
            [] => "\"\"".to_string(),
            [one] if one.is_empty() => "\"\"".to_string(),
            all => all
                .iter()
                .map(|v| escape(v, self.delim))
                .collect::<Vec<_>>()
                .join(&self.delim.to_string()),
        }
    }

    /// Records added after the last one.
    fn append(&self, lines: &[String]) -> Option<(Range<usize>, String)> {
        if lines.is_empty() {
            return None;
        }
        let end = self.parsed.len;
        let mut text = String::new();
        // the last record has no line ending yet
        let open = self
            .parsed
            .records
            .last()
            .is_some_and(|r| Some(&r.end) == self.parsed.next.last());
        if open {
            text.push_str(self.eol);
        }
        text.push_str(&lines.join(self.eol));
        if !open {
            text.push_str(self.eol);
        }
        Some((end..end, text))
    }

    /// Puts `cells` in the table. Cells past the end of a record or of the
    /// table make it longer.
    pub fn set(&self, cells: &BTreeMap<At, String>) -> Edits {
        let mut edits = Edits::new();
        // of the short records, and of the new ones
        let mut longer: BTreeMap<usize, BTreeMap<usize, &String>> = BTreeMap::new();
        for (&(r, c), value) in cells {
            let Some(field) = self.parsed.fields.get(r).and_then(|f| f.get(c)) else {
                longer.entry(r).or_default().insert(c, value);
                continue;
            };
            if self.parsed.values[r][c] == *value {
                continue;
            }
            let mut text = escape(value, self.delim);
            let quoted = self.parsed.quoted[r][c] && !text.starts_with('"');
            if quoted || (value.is_empty() && self.parsed.fields[r].len() == 1) {
                text = format!("\"{text}\"");
            }
            edits.push((field.clone(), text));
        }
        let mut new: Vec<String> = Vec::new();
        for (r, cells) in longer {
            let have = self.parsed.fields.get(r).map_or(0, Vec::len);
            let Some(last) = cells.iter().rev().find(|c| !c.1.is_empty()).map(|c| *c.0) else {
                continue;
            };
            if r < self.records() {
                let end = self.parsed.records[r].end;
                let mut text = String::new();
                for c in have..=last {
                    text.push(self.delim);
                    text.push_str(&escape(cells.get(&c).map_or("", |v| v), self.delim));
                }
                edits.push((end..end, text));
                continue;
            }
            let fields: Vec<String> = (0..self.parsed.cols.max(last + 1))
                .map(|c| cells.get(&c).map_or(String::new(), |v| v.to_string()))
                .collect();
            // rows passed over are there, and empty
            let blank = vec![String::new(); self.parsed.cols.max(1)];
            while self.records() + new.len() < r {
                new.push(self.line(&blank));
            }
            new.push(self.line(&fields));
        }
        edits.extend(self.append(&new));
        tidy(edits)
    }

    /// The formulas that change with the rows or columns, but for those of
    /// the cells `gone`.
    fn formulas(&self, rows: bool, change: &Change, gone: impl Fn(At) -> bool) -> Edits {
        let mut edits = Edits::new();
        for (r, row) in self.parsed.values.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                if !formula::is_formula(v) || gone((r, c)) {
                    continue;
                }
                if let Some(new) = formula::adjusted(v, self.comma, rows, change) {
                    let text = escape(&new, self.delim);
                    edits.push((self.parsed.fields[r][c].clone(), text));
                }
            }
        }
        edits
    }

    /// Adds `count` empty rows before the record `at`.
    pub fn insert_rows(&self, at: usize, count: usize) -> Edits {
        let blank = self.line(&vec![String::new(); self.parsed.cols.max(1)]);
        let lines = vec![blank; count];
        let mut edits = self.formulas(true, &Change::Insert { at, count }, |_| false);
        match self.parsed.records.get(at) {
            Some(r) => {
                let text: String = lines.iter().map(|l| format!("{l}{}", self.eol)).collect();
                edits.push((r.start..r.start, text));
            }
            None => edits.extend(self.append(&lines)),
        }
        tidy(edits)
    }

    /// Takes the records `gone` (sorted) away.
    pub fn delete_rows(&self, gone: &[usize]) -> Edits {
        let p = self.parsed;
        let mut edits = self.formulas(true, &Change::Delete(gone.to_vec()), |(r, _)| {
            gone.binary_search(&r).is_ok()
        });
        let mut i = 0;
        while i < gone.len() {
            let first = i;
            while i + 1 < gone.len() && gone[i + 1] == gone[i] + 1 {
                i += 1;
            }
            let (a, b) = (gone[first], gone[i]);
            i += 1;
            // the last record without a line ending takes the one before it
            let open = p.records[b].end == p.next[b];
            let start = if open && a > 0 {
                p.records[a - 1].end
            } else {
                p.records[a].start
            };
            edits.push((start..p.next[b], String::new()));
        }
        tidy(edits)
    }

    /// Adds `count` empty columns before the column `at`.
    pub fn insert_cols(&self, at: usize, count: usize) -> Edits {
        let mut edits = self.formulas(false, &Change::Insert { at, count }, |_| false);
        let text = self.delim.to_string().repeat(count);
        for (r, fields) in self.parsed.fields.iter().enumerate() {
            let pos = match fields.get(at) {
                Some(f) => f.start,
                None if fields.len() == at => self.parsed.records[r].end,
                // a short record has no fields there
                None => continue,
            };
            edits.push((pos..pos, text.clone()));
        }
        tidy(edits)
    }

    /// Takes the columns `gone` (sorted, and not all of them) away.
    pub fn delete_cols(&self, gone: &[usize]) -> Edits {
        let is_gone = |c: usize| gone.binary_search(&c).is_ok();
        // what is left of a record must not be a blank line
        let blank = |r: usize| {
            let mut left = (0..self.parsed.fields[r].len()).filter(|c| !is_gone(*c));
            match (left.next(), left.next()) {
                (None, _) => true,
                (Some(c), None) => self.parsed.fields[r][c].is_empty(),
                _ => false,
            }
        };
        let mut edits = self.formulas(false, &Change::Delete(gone.to_vec()), |(_, c)| is_gone(c));
        for (r, fields) in self.parsed.fields.iter().enumerate() {
            if blank(r) {
                edits.push((self.parsed.records[r].clone(), "\"\"".to_string()));
                continue;
            }
            let mut c = 0;
            while c < fields.len() {
                if !is_gone(c) {
                    c += 1;
                    continue;
                }
                let first = c;
                while c < fields.len() && is_gone(c) {
                    c += 1;
                }
                let range = match fields.get(c) {
                    Some(next) => fields[first].start..next.start,
                    None => fields[first - 1].end..fields[c - 1].end,
                };
                edits.push((range, String::new()));
            }
        }
        tidy(edits)
    }
}

/// A block of cells from the clipboard. Spreadsheets give tabs between the
/// cells; text of several lines that all have the table's delimiter is
/// taken apart too.
pub fn read_block(text: &str, delim: char) -> Vec<Vec<String>> {
    let lines: Vec<&str> = text.lines().collect();
    let by = if text.contains('\t') {
        '\t'
    } else if lines.len() > 1 {
        let n = super::count_outside_quotes(lines[0], delim);
        let same = lines
            .iter()
            .all(|l| super::count_outside_quotes(l, delim) == n);
        if n > 0 && same {
            delim
        } else {
            '\t'
        }
    } else {
        return vec![vec![text.trim_end_matches(['\r', '\n']).to_string()]];
    };
    super::parse_with(text, by, true).values
}

/// Cells as the clipboard has them: tabs between, quoted where needed.
pub fn write_block(rows: &[Vec<String>]) -> String {
    let field = |v: &String| {
        if v.contains(['\t', '\n', '\r']) || v.starts_with('"') {
            format!("\"{}\"", v.replace('"', "\"\""))
        } else {
            v.clone()
        }
    };
    let line = |r: &Vec<String>| r.iter().map(field).collect::<Vec<_>>().join("\t");
    match rows {
        // one cell is its text
        [one] if one.len() == 1 => one[0].clone(),
        _ => rows.iter().map(line).collect::<Vec<_>>().join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::*;

    fn with(text: &str, f: impl Fn(&Source) -> Edits) -> String {
        let parsed = parse(text, ',');
        let source = Source {
            parsed: &parsed,
            delim: ',',
            eol: if text.contains("\r\n") { "\r\n" } else { "\n" },
            comma: false,
        };
        apply(text, &f(&source))
    }

    fn set(text: &str, cells: &[(usize, usize, &str)]) -> String {
        let cells = cells
            .iter()
            .map(|(r, c, v)| ((*r, *c), v.to_string()))
            .collect();
        with(text, |s| s.set(&cells))
    }

    #[test]
    fn sets_cells_and_leaves_the_rest() {
        let t = "a, b ,\"c\"\n1,2\n";
        assert_eq!(
            set(t, &[(0, 0, "x,y"), (0, 2, "z")]),
            "\"x,y\", b ,\"z\"\n1,2\n"
        );
        // the same value: the text stays as it is
        assert_eq!(set(t, &[(0, 2, "c")]), t);
        // past the end of a short record, and of the table
        assert_eq!(set(t, &[(1, 3, "4")]), "a, b ,\"c\"\n1,2,,4\n");
        assert_eq!(set(t, &[(1, 2, "")]), t);
        assert_eq!(set(t, &[(3, 1, "n")]), format!("{t},,\n,n,\n"));
        assert_eq!(set("a,b", &[(1, 0, "c")]), "a,b\nc,");
        assert_eq!(set("a,b\r\n", &[(1, 0, "c")]), "a,b\r\nc,\r\n");
        assert_eq!(set("", &[(0, 1, "c")]), ",c\n");
        // an only field emptied is still a row
        assert_eq!(set("a\nb\n", &[(0, 0, "")]), "\"\"\nb\n");
    }

    #[test]
    fn rows_come_and_go() {
        let t = "n,v\r\na,1\r\nb,2\r\nsum,=SUM(B2:B3)\r\n";
        assert_eq!(
            with(t, |s| s.insert_rows(2, 2)),
            "n,v\r\na,1\r\n,\r\n,\r\nb,2\r\nsum,=SUM(B2:B5)\r\n"
        );
        assert_eq!(
            with(t, |s| s.delete_rows(&[1])),
            "n,v\r\nb,2\r\nsum,=SUM(B2:B2)\r\n"
        );
        assert_eq!(with("a\nb", |s| s.insert_rows(2, 1)), "a\nb\n\"\"");
        assert_eq!(with("a\nb\nc", |s| s.delete_rows(&[1, 2])), "a");
        assert_eq!(with("a\nb\nc", |s| s.delete_rows(&[0, 2])), "b");
        assert_eq!(with("a\nb", |s| s.delete_rows(&[0, 1])), "");
        // a formula right at the start of a line that moves down
        assert_eq!(with("1\n=A1\n", |s| s.insert_rows(0, 1)), "\"\"\n1\n=A2\n");
        assert_eq!(with("=A2\n1\n", |s| s.insert_rows(0, 1)), "\"\"\n=A3\n1\n");
    }

    #[test]
    fn columns_come_and_go() {
        let t = "a,b,c\n1,\"2,5\",=A2\n9\n";
        assert_eq!(
            with(t, |s| s.insert_cols(0, 1)),
            ",a,b,c\n,1,\"2,5\",=B2\n,9\n"
        );
        assert_eq!(
            with(t, |s| s.insert_cols(3, 2)),
            "a,b,c,,\n1,\"2,5\",=A2,,\n9\n"
        );
        assert_eq!(with(t, |s| s.delete_cols(&[1])), "a,c\n1,=A2\n9\n");
        assert_eq!(with(t, |s| s.delete_cols(&[1, 2])), "a\n1\n9\n");
        assert_eq!(
            with(t, |s| s.delete_cols(&[0])),
            "b,c\n\"2,5\",=#REF!\n\"\"\n"
        );
        assert_eq!(with(t, |s| s.delete_cols(&[0, 2])), "b\n\"2,5\"\n\"\"\n");
        assert_eq!(with("a,,c\n", |s| s.delete_cols(&[0, 2])), "\"\"\n");
        // a formula whose text changes beside the column that goes
        assert_eq!(with("1,x,=A1\n", |s| s.delete_cols(&[1])), "1,=A1\n");
        assert_eq!(with("x,=C1,1\n", |s| s.delete_cols(&[0])), "=B1,1\n");
        assert_eq!(with("=C1,x,1\n", |s| s.delete_cols(&[1])), "=B1,1\n");
        assert_eq!(with("=B1,1,x\n", |s| s.delete_cols(&[2])), "=B1,1\n");
    }

    #[test]
    fn blocks_of_the_clipboard() {
        let rows = |t, d| read_block(t, d);
        assert_eq!(rows("1\t2\r\n3\t\r\n", ','), [["1", "2"], ["3", ""]]);
        assert_eq!(rows("1\n\n3\n", ','), [["1"], [""], ["3"]]);
        assert_eq!(rows("1,2\n3,4", ','), [["1", "2"], ["3", "4"]]);
        assert_eq!(rows("1,2\n3,4", ';'), [["1,2"], ["3,4"]]);
        assert_eq!(rows("Hello, you\nthere", ','), [["Hello, you"], ["there"]]);
        assert_eq!(rows("\"quoted\" text\n", ','), [["\"quoted\" text"]]);
        let cells = vec![
            vec!["a\tb".to_string(), "\"q\"".into(), "two\nlines".into()],
            vec![String::new(), "x".into(), String::new()],
        ];
        assert_eq!(rows(&write_block(&cells), ','), cells);
        assert_eq!(write_block(&[vec!["a\nb".into()]]), "a\nb");
    }
}
