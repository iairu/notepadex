//! Excel workbooks (`.xlsx`, `.xlsm`) as tables of texts.
//!
//! [`Book::read`] gives a sheet as rows of texts: numbers as they are,
//! dates as `2026-12-24`, percentages as `25%`, formulas as `=SUM(A1:A3)`
//! with the result Excel stored for them. [`Book::write`] puts changed
//! cells into the file and leaves everything else in it as it was: other
//! sheets, formatting, charts, pictures and macros are copied byte for byte.
//! [`create`] makes a new workbook.

mod formula;
mod package;
mod read;
mod style;
mod value;
mod write;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub use package::{is_protected, About, Book, SheetInfo};
pub use write::create;

/// A cell, by row and column from 0.
pub type At = (usize, usize);

/// What Excel can hold.
pub const MAX_ROWS: usize = 1_048_576;
pub const MAX_COLS: usize = 16_384;
/// The most characters of a cell.
pub const MAX_TEXT: usize = 32_767;

/// The cells of a sheet, from A1 on.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    /// Every row is as long as the widest one.
    pub rows: Vec<Vec<String>>,
    /// The formulas, whose texts are in `rows`.
    pub formulas: HashMap<At, Formula>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Formula {
    /// The result that was stored with it, if any was.
    pub result: Option<Outcome>,
    pub kind: Kind,
}

/// The result of a formula.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub text: String,
    pub number: Option<f64>,
}

/// How the number of a cell is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    General,
    Date,
    DateTime,
    Time,
    /// Hours may be more than 24.
    Duration,
    Percent,
    /// Numbers typed into it are texts.
    Text,
}

/// What to write into a sheet.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Changes {
    /// The new texts of cells, an empty one for a cell that is cleared.
    pub cells: BTreeMap<At, String>,
    /// The results of formulas, so that programs that do not calculate see
    /// them. Those that are not known are left out.
    pub results: HashMap<At, Outcome>,
    /// The texts have decimals written `2,5`.
    pub comma: bool,
}

/// A number of a cell as it is shown for `kind`. `date1904`: the workbook
/// counts its days from 1904.
pub fn show(v: f64, kind: Kind, date1904: bool) -> String {
    value::show(v, kind, date1904)
}

/// `B3`
pub fn cell_name((row, col): At) -> String {
    format!("{}{}", column_name(col), row + 1)
}

pub(crate) fn column_name(mut c: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (c % 26) as u8);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s.iter().rev().map(|b| *b as char).collect()
}

/// `B3`, without dollar signs.
pub(crate) fn parse_cell(name: &str) -> Option<At> {
    let digits = name.find(|c: char| c.is_ascii_digit())?;
    let (letters, row) = name.split_at(digits);
    let row: usize = row.parse().ok()?;
    let col = parse_column(letters)?;
    (1..=MAX_ROWS).contains(&row).then(|| (row - 1, col))
}

pub(crate) fn parse_column(letters: &str) -> Option<usize> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut n = 0usize;
    for b in letters.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        n = n * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1;
    }
    (n <= MAX_COLS).then(|| n - 1)
}

/// `A1:C9`, or one cell.
pub(crate) fn parse_range(range: &str) -> Option<(At, At)> {
    let (a, b) = range.split_once(':').unwrap_or((range, range));
    Some((parse_cell(a)?, parse_cell(b)?))
}
