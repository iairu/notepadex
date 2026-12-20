//! Cells of a script: the lines between `# %%` markers, as Jupytext's
//! "percent" format, VS Code, Spyder and Zed write them.
//!
//! A marker is a line comment followed by `%%`: `# %%`, `#%%`, `// %%`,
//! `-- %%`, `% %%` or `;; %%`, then an optional title and an optional
//! `[markdown]` (or `[md]`, `[raw]`) for a cell that is not code. Text
//! before the first marker is a cell of its own; a script without markers
//! is one cell.

/// What a cell holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Code,
    Markdown,
    Raw,
}

impl CellKind {
    /// The `cell_type` of a notebook cell.
    pub fn as_str(self) -> &'static str {
        match self {
            CellKind::Code => "code",
            CellKind::Markdown => "markdown",
            CellKind::Raw => "raw",
        }
    }
}

/// A cell, in lines of the document (0-based).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// Its first line: the marker, or the first line of the document.
    pub start: usize,
    /// The line after its last.
    pub end: usize,
    /// Its first line after the marker.
    pub body: usize,
    pub kind: CellKind,
    /// The text after `%%` and before `[markdown]`, trimmed.
    pub title: String,
    /// It starts with a marker.
    pub marked: bool,
}

impl Cell {
    /// The line its output goes under: its last line that is not blank,
    /// else its marker.
    pub fn last_line(&self, lines: &[&str]) -> usize {
        (self.body..self.end)
            .rev()
            .find(|&l| lines.get(l).is_some_and(|t| !t.trim().is_empty()))
            .unwrap_or(self.start)
    }

    /// The lines of its body, without the blank lines at its end.
    pub fn source(&self, lines: &[&str]) -> String {
        let end = self.last_line(lines);
        if end < self.body {
            return String::new();
        }
        lines[self.body..=end.min(lines.len().saturating_sub(1))]
            .iter()
            .map(|l| l.trim_end_matches('\r'))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn contains(&self, line: usize) -> bool {
        (self.start..self.end).contains(&line)
    }
}

/// Is `line` a cell marker: its kind and title if so.
pub fn marker(line: &str) -> Option<(CellKind, String)> {
    let t = line.trim_start();
    let rest = ["#", "//", "--", ";;", "%"]
        .iter()
        .find_map(|c| t.strip_prefix(c))?
        .trim_start();
    let rest = rest.strip_prefix("%%")?;
    // `# %%%` and `# %%x` are not markers
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        return None;
    }
    let mut title = rest.trim().to_string();
    let mut kind = CellKind::Code;
    for (tag, k) in [
        ("[markdown]", CellKind::Markdown),
        ("[md]", CellKind::Markdown),
        ("[raw]", CellKind::Raw),
    ] {
        if let Some(i) = title.find(tag) {
            kind = k;
            // what follows the tag is cell metadata (`key="value"`)
            title.truncate(i);
            title = title.trim().to_string();
            break;
        }
    }
    Some((kind, title))
}

/// The cells of `text`.
pub fn split(text: &str) -> Vec<Cell> {
    let lines: Vec<&str> = text.split('\n').collect();
    split_lines(&lines)
}

/// The cells of a document's lines.
pub fn split_lines(lines: &[&str]) -> Vec<Cell> {
    let mut cells = Vec::new();
    let mut open: Option<Cell> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some((kind, title)) = marker(line) {
            if let Some(mut c) = open.take() {
                c.end = i;
                cells.push(c);
            } else if i > 0 && lines[..i].iter().any(|l| !l.trim().is_empty()) {
                cells.push(unmarked(0, i));
            }
            open = Some(Cell {
                start: i,
                end: i + 1,
                body: i + 1,
                kind,
                title,
                marked: true,
            });
        }
    }
    match open {
        Some(mut c) => {
            c.end = lines.len();
            cells.push(c);
        }
        None => cells.push(unmarked(0, lines.len())),
    }
    cells
}

fn unmarked(start: usize, end: usize) -> Cell {
    Cell {
        start,
        end,
        body: start,
        kind: CellKind::Code,
        title: String::new(),
        marked: false,
    }
}

/// The cell `line` is in.
pub fn cell_at(cells: &[Cell], line: usize) -> Option<&Cell> {
    cells
        .iter()
        .find(|c| c.contains(line))
        .or_else(|| cells.last().filter(|c| line >= c.end))
}

/// The document has `%%` markers (else it is run line by line).
pub fn has_markers(text: &str) -> bool {
    text.split('\n').any(|l| marker(l).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        assert_eq!(marker("# %%"), Some((CellKind::Code, String::new())));
        assert_eq!(marker("#%% Load"), Some((CellKind::Code, "Load".into())));
        assert_eq!(
            marker("# %% Notes [markdown]"),
            Some((CellKind::Markdown, "Notes".into()))
        );
        assert_eq!(marker("// %% [raw]"), Some((CellKind::Raw, String::new())));
        assert_eq!(marker("  -- %%"), Some((CellKind::Code, String::new())));
        assert_eq!(marker("# %%%"), None);
        assert_eq!(marker("x = 1 # %%"), None);
        assert_eq!(marker("print('%%')"), None);
    }

    #[test]
    fn splits_at_markers() {
        let text = "import os\n\n# %% One\na = 1\n\n\n# %% [markdown]\n# Hi\n# %%\nb = 2\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let cells = split(text);
        assert_eq!(cells.len(), 4);
        assert!(!cells[0].marked);
        assert_eq!(cells[0].source(&lines), "import os");
        assert_eq!((cells[1].start, cells[1].end), (2, 6));
        assert_eq!(cells[1].title, "One");
        assert_eq!(cells[1].source(&lines), "a = 1");
        assert_eq!(cells[1].last_line(&lines), 3);
        assert_eq!(cells[2].kind, CellKind::Markdown);
        assert_eq!(cells[3].source(&lines), "b = 2");
        assert_eq!(cell_at(&cells, 4).unwrap().start, 2);
        assert_eq!(cell_at(&cells, 99).unwrap().start, 8);
    }

    #[test]
    fn no_markers_one_cell() {
        let cells = split("x = 1\ny = 2");
        assert_eq!(cells.len(), 1);
        assert_eq!((cells[0].start, cells[0].end), (0, 2));
        assert!(!has_markers("x = 1"));
    }

    #[test]
    fn empty_cell_output_under_marker() {
        let text = "# %%\n\n# %%\nx";
        let lines: Vec<&str> = text.split('\n').collect();
        let cells = split(text);
        assert_eq!(cells[0].last_line(&lines), 0);
        assert_eq!(cells[0].source(&lines), "");
    }
}
