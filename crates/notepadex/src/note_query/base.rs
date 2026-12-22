//! Obsidian's Bases: a `.base` file or a ```` ```base ```` block, YAML
//! with filters, formulas and the views that show the notes.
//!
//! ```text
//! filters:
//!   and:
//!     - file.hasTag("book")
//!     - status != "done"
//! formulas:
//!   left: pages - read
//! properties:
//!   formula.left:
//!     displayName: Pages left
//! views:
//!   - type: table
//!     name: Reading
//!     order: [file.name, status, formula.left]
//!     sort:
//!       - property: status
//!         direction: DESC
//!     groupBy: author
//!     limit: 20
//! ```

use super::dql::all_of;
use super::expr::{err, parse as parse_expr, Error, Expr, Op};
use super::value::Value;
use super::{Column, Query, Sort, View};
use crate::front_matter::unquote;

// ----- the YAML of bases -------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Yaml {
    Null,
    Text(String),
    List(Vec<Yaml>),
    Map(Vec<(String, Yaml)>),
}

impl Yaml {
    fn get(&self, key: &str) -> Option<&Yaml> {
        match self {
            Yaml::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Yaml::Text(t) => Some(t),
            _ => None,
        }
    }

    fn list(&self) -> &[Yaml] {
        match self {
            Yaml::List(l) => l,
            _ => &[],
        }
    }
}

struct Lines<'a> {
    /// (byte offset, indent, the line without its indent and comment)
    lines: Vec<(usize, usize, &'a str)>,
    at: usize,
}

/// Reads block maps and lists, `[a, b]` lists and scalars.
pub fn yaml(src: &str) -> Result<Yaml, Error> {
    let mut lines = Vec::new();
    let mut offset = 0;
    for l in src.split_inclusive('\n') {
        let line = l.trim_end();
        let t = line.trim_start_matches(' ');
        if t.starts_with('\t') {
            return err(offset, "Indent with spaces, not tabs");
        }
        if !t.is_empty() && !t.starts_with('#') && t != "---" {
            lines.push((offset, line.len() - t.len(), t));
        }
        offset += l.len();
    }
    let mut l = Lines { lines, at: 0 };
    let Some(&(_, indent, _)) = l.lines.first() else {
        return Ok(Yaml::Null);
    };
    let v = l.block(indent, 0)?;
    match l.lines.get(l.at) {
        Some(&(at, _, t)) => err(at, format!("\"{t}\" is not indented as the lines above it")),
        None => Ok(v),
    }
}

/// `key: value`, the key as it is written; None when it is no such line.
fn split_key(t: &str) -> Option<(String, &str)> {
    let (raw, rest) = if t.starts_with(['"', '\'']) {
        let q = t.as_bytes()[0] as char;
        let end = t[1..].find(q)? + 2;
        (&t[..end], t[end..].strip_prefix(':')?)
    } else {
        let at = t
            .match_indices(':')
            .map(|(i, _)| i)
            .find(|&i| t[i + 1..].is_empty() || t[i + 1..].starts_with(' '))?;
        (&t[..at], &t[at + 1..])
    };
    // an expression with a colon in a text is no key: `x == "a: b"`
    if !raw.starts_with(['"', '\'']) && raw.contains(['"', '\'', '(', '=']) {
        return None;
    }
    let key = unquote(raw).0;
    (!key.is_empty() && (rest.is_empty() || rest.starts_with(' '))).then(|| (key, rest.trim()))
}

impl Lines<'_> {
    /// The map or list whose lines start at `indent`.
    fn block(&mut self, indent: usize, depth: usize) -> Result<Yaml, Error> {
        let (at, _, first) = self.lines[self.at];
        if depth > 20 {
            return err(at, "The lines are nested too deeply");
        }
        if first == "-" || first.starts_with("- ") {
            let mut out = Vec::new();
            while let Some(&(at, i, t)) = self.lines.get(self.at) {
                if i != indent || !(t == "-" || t.starts_with("- ")) {
                    break;
                }
                let item = t[1..].trim_start();
                let inner = indent + t.len() - item.len();
                if item.is_empty() {
                    self.at += 1;
                    out.push(self.under(indent, depth)?);
                } else if split_key(item).is_some() || item.starts_with("- ") {
                    // a map or list that starts on the dash's line
                    self.lines[self.at] = (at + t.len() - item.len(), inner, item);
                    out.push(self.block(inner, depth + 1)?);
                } else {
                    self.at += 1;
                    out.push(scalar(item));
                }
            }
            return Ok(Yaml::List(out));
        }
        let mut out: Vec<(String, Yaml)> = Vec::new();
        while let Some(&(at, i, t)) = self.lines.get(self.at) {
            if i != indent || t.starts_with("- ") {
                break;
            }
            let Some((key, value)) = split_key(t) else {
                return err(at, format!("\"{t}\" should be \"name: value\""));
            };
            self.at += 1;
            let value = match value {
                "" => match self.lines.get(self.at) {
                    // a list may be as far left as its key
                    Some(&(_, i, t)) if i == indent && (t == "-" || t.starts_with("- ")) => {
                        self.block(indent, depth + 1)?
                    }
                    _ => self.under(indent, depth)?,
                },
                "|" | ">" | "|-" | ">-" => {
                    let mut text = Vec::new();
                    while let Some(&(_, i, t)) = self.lines.get(self.at) {
                        if i <= indent {
                            break;
                        }
                        text.push(t);
                        self.at += 1;
                    }
                    Yaml::Text(text.join("\n"))
                }
                v => scalar(v),
            };
            out.push((key, value));
        }
        Ok(Yaml::Map(out))
    }

    /// What is indented under a line at `indent`.
    fn under(&mut self, indent: usize, depth: usize) -> Result<Yaml, Error> {
        match self.lines.get(self.at) {
            Some(&(_, i, _)) if i > indent => self.block(i, depth + 1),
            _ => Ok(Yaml::Null),
        }
    }
}

fn scalar(v: &str) -> Yaml {
    if let Some(inner) = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return Yaml::List(
            crate::front_matter::split_items(inner)
                .into_iter()
                .map(Yaml::Text)
                .collect(),
        );
    }
    match unquote(v) {
        (t, false) if t.is_empty() || t == "null" || t == "~" => Yaml::Null,
        (t, _) => Yaml::Text(t),
    }
}

// ----- the base ------------------------------------------------------------------

/// An error in an expression of the YAML: at that expression.
fn expr(src: &str, whole: &str) -> Result<Expr, Error> {
    parse_expr(src, false).map_err(|e| Error {
        at: whole.find(src).unwrap_or(0),
        message: format!("{} in \"{src}\"", e.message),
    })
}

/// A filter: an expression, or `and:`, `or:` and `not:` lists of them.
fn filter(y: &Yaml, src: &str, depth: usize) -> Result<Expr, Error> {
    if depth > 20 {
        return err(0, "The filters are nested too deeply");
    }
    let each = |y: &Yaml| -> Result<Vec<Expr>, Error> {
        match y {
            Yaml::List(l) => l.iter().map(|f| filter(f, src, depth + 1)).collect(),
            Yaml::Null => Ok(Vec::new()),
            one => Ok(vec![filter(one, src, depth + 1)?]),
        }
    };
    let any_of = |l: Vec<Expr>| {
        l.into_iter()
            .reduce(|a, b| Expr::Bin(Op::Or, Box::new(a), Box::new(b)))
    };
    match y {
        Yaml::Null => Ok(Expr::Lit(Value::Bool(true))),
        Yaml::Text(t) => expr(t, src),
        Yaml::List(_) => Ok(all_of(each(y)?)),
        Yaml::Map(m) => {
            let mut all = Vec::new();
            for (k, v) in m {
                let list = each(v)?;
                match k.as_str() {
                    "and" => all.push(all_of(list)),
                    "or" => all.extend(any_of(list)),
                    "not" => all.extend(any_of(list).map(|e| Expr::Not(Box::new(e)))),
                    k => {
                        return err(
                            src.find(k).unwrap_or(0),
                            format!("A filter is and, or or not, not \"{k}\""),
                        )
                    }
                }
            }
            Ok(all_of(all))
        }
    }
}

/// A property as views name it: `status`, `note.due date`, `file.name` or
/// `formula.left`.
fn property(id: &str) -> Expr {
    let member =
        |of: &str, name: &str| Expr::Member(Box::new(Expr::Var(of.to_string())), name.to_string());
    match id.split_once('.') {
        Some((of @ ("file" | "note" | "formula" | "this"), name)) => member(of, name),
        _ => member("note", id),
    }
}

/// The name of a property's column when the base gives it none.
fn default_name(id: &str) -> String {
    match id {
        "file.name" | "file.basename" | "file.file" => "Name".into(),
        "file.mtime" => "Modified".into(),
        "file.ctime" => "Created".into(),
        _ => match id.split_once('.') {
            Some(("file", n)) => {
                let mut c = n.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or_default()
            }
            Some(("note" | "formula", n)) => n.to_string(),
            _ => id.to_string(),
        },
    }
}

fn direction(y: &Yaml) -> bool {
    y.get("direction")
        .and_then(Yaml::text)
        .is_some_and(|d| d.to_lowercase().starts_with("desc"))
}

/// The views of a base, each a query.
pub fn parse(src: &str) -> Result<Vec<Query>, Error> {
    let y = yaml(src)?;
    if !matches!(y, Yaml::Map(_) | Yaml::Null) {
        return err(0, "A base starts with filters:, formulas: or views:");
    }
    let mut formulas = Vec::new();
    if let Some(Yaml::Map(m)) = y.get("formulas") {
        for (name, f) in m {
            if let Some(f) = f.text() {
                formulas.push((name.clone(), expr(f, src)?));
            }
        }
    }
    let base_filter = y.get("filters").map(|f| filter(f, src, 0)).transpose()?;
    let name_of = |id: &str| -> String {
        let props = y.get("properties");
        let of = |id: &str| {
            props?
                .get(id)?
                .get("displayName")?
                .text()
                .map(str::to_string)
        };
        let bare = id.strip_prefix("note.");
        of(id)
            .or_else(|| match bare {
                Some(b) => of(b),
                None => of(&format!("note.{id}")),
            })
            .unwrap_or_else(|| default_name(id))
    };
    let default_view = [Yaml::Map(Vec::new())];
    let views = match y.get("views").map(Yaml::list) {
        Some(v) if !v.is_empty() => v,
        _ => &default_view,
    };
    let mut out = Vec::new();
    for v in views {
        let kind = v.get("type").and_then(Yaml::text).unwrap_or("table");
        let view = match kind {
            "table" => View::Table,
            "list" => View::List,
            "cards" => View::Cards,
            // a map or a plugin's view: its notes as a table
            _ => View::Table,
        };
        let mut filters: Vec<Expr> = base_filter.iter().cloned().collect();
        if let Some(f) = v.get("filters") {
            filters.push(filter(f, src, 0)?);
        }
        let mut order: Vec<&str> = v
            .get("order")
            .map(|o| o.list().iter().filter_map(Yaml::text).collect())
            .unwrap_or_default();
        if order.is_empty() {
            order.push("file.name");
        }
        let sort = v.get("sort").map(Yaml::list).unwrap_or(&[]);
        let group = v.get("groupBy").or_else(|| v.get("group_by"));
        let group_id = group.and_then(|g| g.text().or_else(|| g.get("property")?.text()));
        out.push(Query {
            view,
            name: v
                .get("name")
                .and_then(Yaml::text)
                .unwrap_or(match view {
                    View::Table => "Table",
                    View::List => "List",
                    View::Cards => "Cards",
                })
                .to_string(),
            columns: order
                .iter()
                .map(|id| Column {
                    name: name_of(id),
                    // the name of a note opens it
                    expr: match *id {
                        "file.name" | "file.basename" => property("file.link"),
                        id => property(id),
                    },
                })
                .collect(),
            filters,
            sort: sort
                .iter()
                .filter_map(|s| {
                    let id = s
                        .text()
                        .or_else(|| s.get("property")?.text())
                        .or_else(|| s.get("column")?.text())?;
                    Some(Sort {
                        expr: property(id),
                        desc: direction(s),
                    })
                })
                .collect(),
            group: group_id.map(|id| Column {
                name: name_of(id),
                expr: property(id),
            }),
            group_desc: group.is_some_and(direction),
            limit: v
                .get("limit")
                .and_then(Yaml::text)
                .and_then(|l| l.parse().ok()),
            image: v.get("image").and_then(Yaml::text).map(property),
            formulas: formulas.clone(),
            bases: true,
            ..Query::default()
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_yaml() {
        let t = |s: &str| Yaml::Text(s.into());
        let y = yaml(
            "a: 1 # one\nb:\n- x\n- k: v\n  l: \"q: r\"\nc: [p, 'q, r']\nd:\n  e:\n    f: g\n",
        )
        .unwrap();
        assert_eq!(y.get("a"), Some(&t("1")));
        assert_eq!(
            y.get("b"),
            Some(&Yaml::List(vec![
                t("x"),
                Yaml::Map(vec![("k".into(), t("v")), ("l".into(), t("q: r"))])
            ]))
        );
        assert_eq!(y.get("c"), Some(&Yaml::List(vec![t("p"), t("q, r")])));
        assert_eq!(
            y.get("d").unwrap().get("e").unwrap().get("f"),
            Some(&t("g"))
        );
        assert!(yaml("a: 1\n   b: 2\n").is_err());
        assert!(yaml("just text").is_err());
        assert_eq!(yaml("").unwrap(), Yaml::Null);
        // an expression with a colon in its text is one item
        let y = yaml("- status == \"a: b\"\n").unwrap();
        assert_eq!(y.list(), [t("status == \"a: b\"")]);
    }

    #[test]
    fn views() {
        let q = parse(
            "filters:\n  and:\n    - file.hasTag(\"book\")\n    - not:\n        - status == \"done\"\nproperties:\n  note.pages:\n    displayName: Length\nviews:\n  - type: cards\n    name: Shelf\n    order:\n      - file.name\n      - pages\n    sort:\n      - property: pages\n        direction: DESC\n    groupBy:\n      property: note.author\n      direction: DESC\n    limit: 5\n  - type: table\n",
        )
        .unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!((q[0].view, q[0].name.as_str()), (View::Cards, "Shelf"));
        assert_eq!(q[0].columns[1].name, "Length");
        assert_eq!(q[0].columns[1].expr.property(), Some("pages"));
        assert!(q[0].sort[0].desc && q[0].group_desc);
        assert_eq!(q[0].limit, Some(5));
        assert_eq!(q[1].columns[0].name, "Name");
        let e = parse("filters: nope(1)\n").unwrap_err();
        assert!(e.message.contains("There is no function nope()"), "{e:?}");
        assert_eq!(e.at, 9);
    }
}
