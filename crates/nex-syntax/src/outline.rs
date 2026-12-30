//! The outline of a document from its syntax tree, as zedex makes it
//! (`Buffer::outline_items_containing` of its `language` crate): the
//! items an `outline.scm` query captures (`@item`), named by their
//! `@name` and `@context` captures and nested by containment. The
//! breadcrumbs show the items around the caret
//! ([`symbols_containing`]), the Function List and the palette's `@`
//! all of them.

use std::ops::Range;
use streaming_iterator::StreamingIterator;
use tree_sitter::{Language, Query, QueryCursor, Tree};

/// An `outline.scm` query and the indices of its captures.
pub struct OutlineConfig {
    pub query: Query,
    item: u32,
    name: u32,
    context: Option<u32>,
    extra_context: Option<u32>,
    open: Option<u32>,
    close: Option<u32>,
    annotation: Option<u32>,
}

impl OutlineConfig {
    /// Compiles `source`, leaving out patterns for node types the grammar
    /// does not have (see [`crate::registry::lenient_query`]). `None`
    /// when the query is empty, broken, or has no `@item` or `@name`.
    pub fn new(language: &Language, source: &str) -> Option<(OutlineConfig, Vec<String>)> {
        if source.trim().is_empty() {
            return None;
        }
        let (query, dropped) = crate::registry::lenient_query(language, source).ok()?;
        let ix = |n: &str| query.capture_index_for_name(n);
        Some((
            OutlineConfig {
                item: ix("item")?,
                name: ix("name")?,
                context: ix("context"),
                extra_context: ix("context.extra"),
                open: ix("open"),
                close: ix("close"),
                annotation: ix("annotation"),
                query,
            },
            dropped,
        ))
    }
}

/// One item of the outline.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutlineItem {
    /// How many items contain it.
    pub depth: usize,
    /// The whole item (bytes).
    pub range: Range<usize>,
    /// Its name (bytes): where the caret goes when it is picked.
    pub name_range: Range<usize>,
    /// The context and name, as they read in the document, joined by
    /// single spaces (`pub fn main`, `impl Display for Point`).
    pub text: String,
    /// Where the name is within `text`, for drawing it in bold.
    pub name_ranges: Vec<Range<usize>>,
    /// Inside the braces of its body (bytes), when the query marks them.
    pub body: Option<Range<usize>>,
    /// Comments and attributes just above it (bytes), when the query
    /// marks them.
    pub annotation: Option<Range<usize>>,
}

/// The outline of the document `text` parsed as `tree`, in document order
/// (items that start at the same place: the outer one first). With
/// `extra_context`, `@context.extra` captures (a function's parameters in
/// some queries) are part of the text.
pub fn outline(
    config: &OutlineConfig,
    tree: &Tree,
    text: &str,
    extra_context: bool,
) -> Vec<OutlineItem> {
    let bytes = text.as_bytes();
    let mut items: Vec<OutlineItem> = Vec::new();
    // rows of annotations (comments, attributes), merged when adjacent
    let mut annotations: Vec<(usize, usize, Range<usize>)> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&config.query, tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        let Some(item) = m.captures().iter().find(|c| c.index == config.item) else {
            if let Some(c) = m
                .captures()
                .iter()
                .find(|c| Some(c.index) == config.annotation)
            {
                let (mut a, mut b) = (c.node.start_position().row, c.node.end_position().row);
                if b > a && c.node.end_position().column == 0 {
                    b -= 1;
                }
                let r = c.node.byte_range();
                match annotations.last_mut() {
                    Some(last) if last.1 + 1 >= a => {
                        a = last.0;
                        *last = (a, b.max(last.1), last.2.start..r.end.max(last.2.end));
                    }
                    _ => annotations.push((a, b, r)),
                }
            }
            continue;
        };
        // the parts that make up the text: names and contexts, each cut
        // at the end of its first line
        let mut parts: Vec<(Range<usize>, bool)> = Vec::new();
        let (mut open, mut close) = (None, None);
        for c in m.captures() {
            let is_name = c.index == config.name;
            if is_name
                || Some(c.index) == config.context
                || (extra_context && Some(c.index) == config.extra_context)
            {
                let mut r = c.node.byte_range();
                if let Some(nl) = text[r.clone()].find('\n') {
                    r.end = r.start + nl;
                }
                let t = text[r.clone()].trim_end();
                r.end = r.start + t.len();
                if !r.is_empty() {
                    parts.push((r, is_name));
                }
            } else if Some(c.index) == config.open {
                open = Some(c.node.end_byte());
            } else if Some(c.index) == config.close {
                close = Some(c.node.start_byte());
            }
        }
        // captures come in pattern order; the text reads in document order
        parts.sort_by_key(|(r, _)| r.start);
        parts.dedup_by(|b, a| b.0 == a.0);
        let Some(name_range) = parts
            .iter()
            .filter(|(_, n)| *n)
            .map(|(r, _)| r.clone())
            .reduce(|a, b| a.start..b.end)
        else {
            continue;
        };
        let mut s = String::new();
        let mut name_ranges: Vec<Range<usize>> = Vec::new();
        let mut last_end = None;
        for (r, is_name) in &parts {
            let spaced = !s.is_empty() && last_end.is_some_and(|e| r.start > e);
            if spaced {
                s.push(' ');
            }
            let at = s.len();
            s.push_str(&text[r.clone()]);
            if *is_name {
                // names next to each other (`impl Trait for Type`) read as
                // one run of bold, spaces included
                match name_ranges.last_mut() {
                    Some(prev) if spaced && prev.end + 1 == at => prev.end = s.len(),
                    Some(prev) if prev.end == at => prev.end = s.len(),
                    _ => name_ranges.push(at..s.len()),
                }
            }
            last_end = Some(r.end);
        }
        items.push(OutlineItem {
            depth: 0,
            range: item.node.byte_range(),
            name_range,
            text: s,
            name_ranges,
            body: open.zip(close).filter(|(o, c)| o <= c).map(|(o, c)| o..c),
            annotation: None,
        });
    }
    items.sort_by(|a, b| {
        a.range
            .start
            .cmp(&b.range.start)
            .then(b.range.end.cmp(&a.range.end))
    });
    // one item per node, even when two patterns match it
    items.dedup_by(|b, a| a.range == b.range && a.name_range == b.name_range);
    // depths from what contains what; annotations that end on the row
    // just above an item belong to it
    // (the items are in order: each row is counted on from the last one)
    let (mut row, mut counted) = (0, 0);
    let mut row_of = |byte: usize| {
        let byte = byte.min(text.len());
        row += bytes[counted..byte].iter().filter(|b| **b == b'\n').count();
        counted = byte;
        row
    };
    let mut ends: Vec<usize> = Vec::new();
    let mut ann = annotations.into_iter().peekable();
    for item in &mut items {
        while ends.last().is_some_and(|&e| e < item.range.end) {
            ends.pop();
        }
        item.depth = ends.len();
        ends.push(item.range.end);
        let above = row_of(item.range.start).checked_sub(1);
        while let Some((_, end_row, r)) = ann.peek() {
            match above {
                Some(above) if *end_row < above => {
                    ann.next();
                }
                Some(above) if *end_row == above => {
                    item.annotation = Some(r.clone());
                    ann.next();
                    break;
                }
                _ => break,
            }
        }
    }
    items
}

/// The items around byte `offset`, outermost first, one per depth: what
/// the breadcrumbs show. As in zedex, an item that ends or starts right
/// at the caret counts as around it.
pub fn symbols_containing(items: &[OutlineItem], offset: usize) -> Vec<&OutlineItem> {
    let start = offset.saturating_sub(1);
    let end = offset + 1;
    let mut out: Vec<&OutlineItem> = Vec::new();
    for item in items {
        if item.range.end < start || item.range.start > end {
            continue;
        }
        if out.last().is_some_and(|prev| item.depth <= prev.depth) {
            continue;
        }
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammars;

    fn items(grammar: &str, text: &str) -> Vec<OutlineItem> {
        let g = grammars::by_name(grammar).unwrap();
        let language = (g.language)();
        let (config, dropped) =
            OutlineConfig::new(&language, grammars::outline_query(g.name).unwrap()).unwrap();
        assert!(dropped.is_empty(), "{grammar}: {dropped:?}");
        let mut parser = crate::Parser::new();
        parser.set_language(&language).unwrap();
        let tree = parser.parse(text, None).unwrap();
        outline(&config, &tree, text, false)
    }

    fn texts(grammar: &str, text: &str) -> Vec<(usize, String)> {
        items(grammar, text)
            .into_iter()
            .map(|i| (i.depth, i.text))
            .collect()
    }

    #[test]
    fn every_outline_query_compiles_whole() {
        for g in grammars::all() {
            let Some(src) = grammars::outline_query(g.name) else {
                continue;
            };
            let (_, dropped) = OutlineConfig::new(&(g.language)(), src)
                .unwrap_or_else(|| panic!("{}: outline.scm does not compile", g.name));
            assert!(dropped.is_empty(), "{}: {dropped:?}", g.name);
        }
    }

    #[test]
    fn rust_nests_and_names_like_zedex() {
        let src = "/// A point\n#[derive(Debug)]\npub struct Point { x: i32 }\n\nimpl Display for Point {\n    fn fmt(&self) {}\n}\n\nmod a {\n    pub async fn b() {}\n}\n";
        assert_eq!(
            texts("rust", src),
            vec![
                (0, "pub struct Point".to_string()),
                (1, "x".to_string()),
                (0, "impl Display for Point".to_string()),
                (1, "fn fmt".to_string()),
                (0, "mod a".to_string()),
                (1, "pub async fn b".to_string()),
            ]
        );
        let all = items("rust", src);
        // the name is what is bold, and where the caret goes
        assert_eq!(&all[0].text[all[0].name_ranges[0].clone()], "Point");
        assert_eq!(&src[all[0].name_range.clone()], "Point");
        assert_eq!(&all[2].text[all[2].name_ranges[0].clone()], "Display");
        assert_eq!(&all[2].text[all[2].name_ranges[1].clone()], "Point");
        // the doc comment and the attribute above the struct
        let ann = all[0].annotation.clone().unwrap();
        assert_eq!(&src[ann], "/// A point\n#[derive(Debug)]");
        // the body of fmt, between its braces
        assert_eq!(&src[all[3].body.clone().unwrap()], "");
    }

    #[test]
    fn breadcrumbs_are_the_items_around_the_caret() {
        let src = "struct S;\nimpl S {\n    fn a() {\n        let x = 1;\n    }\n    fn b() {}\n}\n\nconst N: u8 = 1;\n// end\n";
        let all = items("rust", src);
        let at = src.find("let x").unwrap();
        let crumbs: Vec<_> = symbols_containing(&all, at)
            .into_iter()
            .map(|i| i.text.as_str())
            .collect();
        assert_eq!(crumbs, ["impl S", "fn a"]);
        let at = src.find("b()").unwrap();
        let crumbs: Vec<_> = symbols_containing(&all, at)
            .into_iter()
            .map(|i| i.text.as_str())
            .collect();
        assert_eq!(crumbs, ["impl S", "fn b"]);
        assert!(symbols_containing(&all, src.len() - 2).is_empty());
    }

    #[test]
    fn markdown_sections_nest() {
        let src = "# One\n\ntext\n\n## Two\n\nmore\n\n# Three\n";
        assert_eq!(
            texts("markdown", src),
            vec![
                (0, "# One".to_string()),
                (1, "## Two".to_string()),
                (0, "# Three".to_string()),
            ]
        );
    }

    #[test]
    fn python_and_json() {
        assert_eq!(
            texts(
                "python",
                "class A:\n    def f(self):\n        pass\n\nasync def g():\n    pass\n"
            ),
            vec![
                (0, "class A".to_string()),
                (1, "def f".to_string()),
                (0, "async def g".to_string()),
            ]
        );
        assert_eq!(
            texts("json", "{\"a\": {\"b\": 1}, \"c\": 2}"),
            vec![
                (0, "a".to_string()),
                (1, "b".to_string()),
                (0, "c".to_string()),
            ]
        );
    }

    #[test]
    fn notepadex_outlines() {
        assert_eq!(
            texts(
                "java",
                "public class A {\n  private int n;\n  public A() {}\n  void run(int x) {}\n}\n"
            ),
            vec![
                (0, "public class A".to_string()),
                (1, "private int n".to_string()),
                (1, "public A()".to_string()),
                (1, "void run( )".to_string()),
            ]
        );
        assert_eq!(
            texts(
                "ruby",
                "module M\n  class C\n    def go\n    end\n  end\nend\n"
            ),
            vec![
                (0, "module M".to_string()),
                (1, "class C".to_string()),
                (2, "def go".to_string()),
            ]
        );
        assert_eq!(
            texts("lua", "local function f() end\nfunction M.g() end\n"),
            vec![
                (0, "local function f".to_string()),
                (0, "function M.g".to_string()),
            ]
        );
        assert_eq!(
            texts(
                "bash",
                "build() {\n  echo\n}\nfunction clean {\n  rm x\n}\n"
            ),
            vec![(0, "build".to_string()), (0, "function clean".to_string())]
        );
        assert_eq!(
            texts("toml", "[package]\nname = \"x\"\n[[bin]]\npath = \"y\"\n"),
            vec![
                (0, "[package]".to_string()),
                (1, "name".to_string()),
                (0, "[[bin]]".to_string()),
                (1, "path".to_string()),
            ]
        );
        assert_eq!(
            texts("ini", "[core]\nname=x\n"),
            vec![(0, "[core]".to_string()), (1, "name".to_string())]
        );
        assert_eq!(
            texts(
                "php",
                "<?php\nnamespace App;\nclass C {\n  function run() {}\n}\nfunction f() {}\n"
            ),
            vec![
                (0, "namespace App".to_string()),
                (0, "class C".to_string()),
                (1, "function run".to_string()),
                (0, "function f".to_string()),
            ]
        );
        assert_eq!(
            texts("xml", "<a><b/><c></c></a>"),
            vec![
                (0, "a".to_string()),
                (1, "b".to_string()),
                (1, "c".to_string()),
            ]
        );
        assert_eq!(
            texts("make", "CC = gcc\nall: main.o\n\tcc main.o\n"),
            vec![(0, "CC".to_string()), (0, "all".to_string())]
        );
    }
}
