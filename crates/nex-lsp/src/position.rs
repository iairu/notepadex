//! LSP positions count UTF-16 code units within a line (unless the server
//! agreed to UTF-8); the editor counts chars.

/// Column of char offset `chars` in `line`, in UTF-16 units (or bytes with
/// `utf8`).
pub fn to_lsp_col(line: &str, chars: usize, utf8: bool) -> u32 {
    line.chars()
        .take(chars)
        .map(|c| if utf8 { c.len_utf8() } else { c.len_utf16() })
        .sum::<usize>() as u32
}

/// Char offset in `line` of an LSP column; past the end clamps to the end,
/// and a column inside a surrogate pair rounds down.
pub fn from_lsp_col(line: &str, col: u32, utf8: bool) -> usize {
    let mut units = 0usize;
    for (i, c) in line.chars().enumerate() {
        let w = if utf8 { c.len_utf8() } else { c.len_utf16() };
        if units + w > col as usize {
            return i;
        }
        units += w;
    }
    line.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_columns() {
        let line = "a😀b";
        assert_eq!(to_lsp_col(line, 0, false), 0);
        assert_eq!(to_lsp_col(line, 2, false), 3);
        assert_eq!(to_lsp_col(line, 3, false), 4);
        assert_eq!(to_lsp_col(line, 2, true), 5);
        assert_eq!(from_lsp_col(line, 3, false), 2);
        assert_eq!(from_lsp_col(line, 2, false), 1);
        assert_eq!(from_lsp_col(line, 99, false), 3);
        assert_eq!(from_lsp_col(line, 5, true), 2);
    }
}
