//! Jupyter notebooks (`.ipynb`, nbformat 4) as a script of cells.
//!
//! A notebook opens as its cells in the percent format (as Jupytext's
//! `py:percent` writes them): each cell starts with `# %%` (the comment
//! of the notebook's language), Markdown and raw cells with
//! `# %% [markdown]` and `# %% [raw]` and their lines commented out. On
//! saving, the cells are read back and written as the notebook again: its
//! metadata, each cell's metadata and id, and the outputs of cells that
//! were not run again are kept.

use crate::cells::{self, CellKind};
use crate::output::{join_text, split_text, Output};
use serde_json::{json, Map, Value};

/// A cell of a notebook.
#[derive(Debug, Clone, PartialEq)]
pub struct NbCell {
    pub kind: CellKind,
    pub source: String,
    pub outputs: Vec<Output>,
    pub execution_count: Option<u64>,
}

impl NbCell {
    pub fn code(source: impl Into<String>) -> NbCell {
        NbCell {
            kind: CellKind::Code,
            source: source.into(),
            outputs: Vec::new(),
            execution_count: None,
        }
    }
}

/// A notebook: its JSON, kept to write back what NotepadEX does not edit.
#[derive(Debug, Clone, PartialEq)]
pub struct Notebook {
    pub json: Value,
}

impl Notebook {
    /// Reads an `.ipynb` file.
    pub fn parse(bytes: &[u8]) -> Result<Notebook, String> {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let json: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("not a notebook: {e}"))?;
        if !json.get("cells").is_some_and(Value::is_array) {
            let major = json.get("nbformat").and_then(Value::as_u64).unwrap_or(0);
            return Err(if major > 0 && major < 4 {
                format!("notebook format {major} is not supported (only 4); open it in Jupyter and save it again")
            } else {
                "not a notebook: no \"cells\"".to_string()
            });
        }
        Ok(Notebook { json })
    }

    /// An empty notebook for `language` (`python`).
    pub fn empty(language: &str) -> Notebook {
        let (name, display) = match language {
            "python" => ("python3", "Python 3"),
            l => (l, l),
        };
        Notebook {
            json: json!({
                "cells": [],
                "metadata": {
                    "kernelspec": {"display_name": display, "language": language, "name": name},
                    "language_info": {"name": language},
                },
                "nbformat": 4,
                "nbformat_minor": 5,
            }),
        }
    }

    /// The notebook's language (`python`, `julia`, `r`...), lowercase.
    pub fn language(&self) -> String {
        let m = &self.json["metadata"];
        m["language_info"]["name"]
            .as_str()
            .or_else(|| m["kernelspec"]["language"].as_str())
            .unwrap_or("python")
            .to_lowercase()
    }

    /// The file extension of its language's scripts (`py`), if it says.
    pub fn file_extension(&self) -> Option<String> {
        self.json["metadata"]["language_info"]["file_extension"]
            .as_str()
            .map(|e| e.trim_start_matches('.').to_lowercase())
    }

    /// The name of the kernelspec it was last run with (`python3`).
    pub fn kernel_name(&self) -> Option<&str> {
        self.json["metadata"]["kernelspec"]["name"].as_str()
    }

    /// The line comment of its language, which starts cell markers.
    pub fn comment(&self) -> &'static str {
        comment_of(&self.language())
    }

    pub fn cells(&self) -> Vec<NbCell> {
        let Some(cells) = self.json["cells"].as_array() else {
            return Vec::new();
        };
        cells
            .iter()
            .map(|c| {
                let kind = match c["cell_type"].as_str() {
                    Some("markdown") => CellKind::Markdown,
                    Some("raw") => CellKind::Raw,
                    _ => CellKind::Code,
                };
                NbCell {
                    kind,
                    source: join_text(&c["source"]),
                    outputs: c["outputs"]
                        .as_array()
                        .map(|a| a.iter().filter_map(Output::from_json).collect())
                        .unwrap_or_default(),
                    execution_count: c["execution_count"].as_u64(),
                }
            })
            .collect()
    }

    /// The notebook as a script of `# %%` cells.
    pub fn to_percent(&self) -> String {
        to_percent(&self.cells(), self.comment())
    }

    /// The notebook with `cells` in place of its own, as JSON.
    pub fn with_cells(&self, cells: &[NbCell]) -> Value {
        let mut json = self.json.clone();
        let old: Vec<Value> = json["cells"].as_array().cloned().unwrap_or_default();
        let minor = json["nbformat_minor"].as_u64().unwrap_or(0);
        let ids = json["nbformat"].as_u64().unwrap_or(4) > 4 || minor >= 5;
        let mut used = vec![false; old.len()];
        // each new cell takes the metadata and id of the old cell it was:
        // the one with the same source, else the one at its place
        let mut matched: Vec<Option<usize>> = cells
            .iter()
            .map(|c| {
                let i = old.iter().enumerate().position(|(i, o)| {
                    !used[i]
                        && o["cell_type"].as_str() == Some(c.kind.as_str())
                        && join_text(&o["source"]) == c.source
                })?;
                used[i] = true;
                Some(i)
            })
            .collect();
        for (n, c) in cells.iter().enumerate() {
            if matched[n].is_none()
                && n < old.len()
                && !used[n]
                && old[n]["cell_type"].as_str() == Some(c.kind.as_str())
            {
                used[n] = true;
                matched[n] = Some(n);
            }
        }
        let mut taken_ids: Vec<String> = Vec::new();
        let mut out = Vec::new();
        for (n, c) in cells.iter().enumerate() {
            let prev = matched[n].map(|i| &old[i]);
            let mut cell = Map::new();
            cell.insert("cell_type".into(), json!(c.kind.as_str()));
            if c.kind == CellKind::Code {
                cell.insert("execution_count".into(), json!(c.execution_count));
            }
            if ids {
                let id = prev
                    .and_then(|p| p["id"].as_str())
                    .filter(|id| !taken_ids.iter().any(|t| t == id))
                    .map(String::from)
                    .unwrap_or_else(|| new_id(n, &c.source, &taken_ids));
                taken_ids.push(id.clone());
                cell.insert("id".into(), json!(id));
            }
            let meta = prev.map_or_else(|| json!({}), |p| p["metadata"].clone());
            cell.insert(
                "metadata".into(),
                if meta.is_object() { meta } else { json!({}) },
            );
            if c.kind == CellKind::Code {
                cell.insert(
                    "outputs".into(),
                    Value::Array(c.outputs.iter().map(Output::to_json).collect()),
                );
            } else if let Some(att) = prev.and_then(|p| p.get("attachments")) {
                // pictures pasted into Markdown cells
                cell.insert("attachments".into(), att.clone());
            }
            cell.insert("source".into(), split_text(&c.source));
            out.push(Value::Object(cell));
        }
        json["cells"] = Value::Array(out);
        json
    }

    /// The notebook with `cells`, as the bytes of its file (indented by
    /// one space, as Jupyter writes it).
    pub fn to_bytes(&self, cells: &[NbCell]) -> Vec<u8> {
        to_bytes(&self.with_cells(cells))
    }
}

/// JSON as Jupyter writes notebooks: indented by one space, non-ASCII
/// kept, a line break at the end.
pub fn to_bytes(json: &Value) -> Vec<u8> {
    use serde::Serialize;
    let mut out = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    // a Value always serializes
    let _ = json.serialize(&mut ser);
    out.push(b'\n');
    out
}

/// An id for a new cell, unlike `taken`.
fn new_id(n: usize, source: &str, taken: &[String]) -> String {
    use std::hash::{Hash, Hasher};
    let mut salt = 0u32;
    loop {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (n, source, salt).hash(&mut h);
        let id = format!("{:08x}", h.finish() as u32);
        if !taken.contains(&id) {
            return id;
        }
        salt += 1;
    }
}

/// The line comment of a notebook language.
pub fn comment_of(language: &str) -> &'static str {
    match language {
        "javascript" | "typescript" | "rust" | "c" | "c++" | "cpp" | "c#" | "csharp" | "java"
        | "go" | "kotlin" | "scala" | "swift" | "dart" | "f#" | "fsharp" | "groovy" => "//",
        "lua" | "sql" | "haskell" | "ada" => "--",
        "matlab" | "octave" | "erlang" | "prolog" => "%",
        "clojure" | "scheme" | "racket" | "common-lisp" | "lisp" => ";;",
        _ => "#",
    }
}

/// Cells as a percent-format script.
pub fn to_percent(cells: &[NbCell], comment: &str) -> String {
    let mut out = String::new();
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        match c.kind {
            CellKind::Code => out.push_str(&format!("{comment} %%\n")),
            CellKind::Markdown => out.push_str(&format!("{comment} %% [markdown]\n")),
            CellKind::Raw => out.push_str(&format!("{comment} %% [raw]\n")),
        }
        let body = c.source.strip_suffix('\n').unwrap_or(&c.source);
        if body.is_empty() {
            continue;
        }
        for line in body.split('\n') {
            if c.kind == CellKind::Code {
                out.push_str(line);
            } else if line.is_empty() {
                out.push_str(comment);
            } else {
                out.push_str(comment);
                out.push(' ');
                out.push_str(line);
            }
            out.push('\n');
        }
    }
    out
}

/// The cells of a percent-format script, without outputs.
pub fn from_percent(text: &str, comment: &str) -> Vec<NbCell> {
    cells_of(text, comment)
        .into_iter()
        .map(|(_, c)| c)
        .collect()
}

/// The cells of a percent-format script with the lines they are on.
pub fn cells_of(text: &str, comment: &str) -> Vec<(cells::Cell, NbCell)> {
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    cells::split_lines(&lines)
        .into_iter()
        .filter(|c| c.marked || !c.source(&lines).is_empty())
        .map(|c| {
            let source = c.source(&lines);
            let source = match c.kind {
                CellKind::Code => source,
                _ => source
                    .split('\n')
                    .map(|l| uncomment(l, comment))
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            let nb = NbCell {
                kind: c.kind,
                source,
                outputs: Vec::new(),
                execution_count: None,
            };
            (c, nb)
        })
        .collect()
}

fn uncomment<'a>(line: &'a str, comment: &str) -> &'a str {
    match line.strip_prefix(comment) {
        Some(rest) => rest.strip_prefix(' ').unwrap_or(rest),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NB: &str = r##"{
 "cells": [
  {
   "cell_type": "markdown",
   "id": "aa11",
   "metadata": {},
   "source": [
    "# Title\n",
    "\n",
    "Some *text*."
   ]
  },
  {
   "cell_type": "code",
   "execution_count": 3,
   "id": "bb22",
   "metadata": {"tags": ["x"]},
   "outputs": [
    {
     "name": "stdout",
     "output_type": "stream",
     "text": [
      "hi\n"
     ]
    }
   ],
   "source": [
    "print('hi')\n",
    "x = 1"
   ]
  }
 ],
 "metadata": {
  "kernelspec": {
   "display_name": "Python 3",
   "language": "python",
   "name": "python3"
  },
  "language_info": {
   "name": "python"
  }
 },
 "nbformat": 4,
 "nbformat_minor": 5
}
"##;

    #[test]
    fn percent_round_trip() {
        let nb = Notebook::parse(NB.as_bytes()).unwrap();
        assert_eq!(nb.language(), "python");
        assert_eq!(nb.kernel_name(), Some("python3"));
        let text = nb.to_percent();
        assert_eq!(
            text,
            "# %% [markdown]\n# # Title\n#\n# Some *text*.\n\n# %%\nprint('hi')\nx = 1\n"
        );
        let cells = from_percent(&text, "#");
        let old = nb.cells();
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].source, old[0].source);
        assert_eq!(cells[1].source, old[1].source);
        // with the outputs it had, the file comes out as it went in
        let mut cells = cells;
        cells[1].outputs = old[1].outputs.clone();
        cells[1].execution_count = old[1].execution_count;
        let back = String::from_utf8(nb.to_bytes(&cells)).unwrap();
        let a: Value = serde_json::from_str(&back).unwrap();
        let b: Value = serde_json::from_str(NB).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn keeps_ids_and_metadata_of_moved_cells() {
        let nb = Notebook::parse(NB.as_bytes()).unwrap();
        let cells = vec![NbCell::code("new = 2"), NbCell::code("print('hi')\nx = 1")];
        let json = nb.with_cells(&cells);
        assert_eq!(json["cells"][1]["id"], "bb22");
        assert_eq!(json["cells"][1]["metadata"]["tags"][0], "x");
        let new_id = json["cells"][0]["id"].as_str().unwrap();
        assert_eq!(new_id.len(), 8);
        assert_ne!(new_id, "bb22");
        assert_eq!(json["cells"][0]["outputs"], json!([]));
        assert_eq!(json["cells"][0]["execution_count"], Value::Null);
    }

    #[test]
    fn text_before_first_marker_is_a_cell() {
        let cells = from_percent("import os\n\n# %%\nx\n", "#");
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].source, "import os");
        let cells = from_percent("\n\n# %%\nx\n", "#");
        assert_eq!(cells.len(), 1);
    }

    #[test]
    fn other_languages() {
        let mut nb = Notebook::empty("javascript");
        nb.json["cells"] = json!([{"cell_type": "code", "source": "1 + 1", "metadata": {}, "outputs": [], "execution_count": null}]);
        assert_eq!(nb.to_percent(), "// %%\n1 + 1\n");
        assert_eq!(
            from_percent("// %% [markdown]\n// hi\n", "//")[0].source,
            "hi"
        );
    }

    #[test]
    fn rejects_other_json() {
        assert!(Notebook::parse(b"{\"a\": 1}").is_err());
        assert!(Notebook::parse(b"{\"nbformat\": 3, \"worksheets\": []}")
            .unwrap_err()
            .contains("format 3"));
    }
}
