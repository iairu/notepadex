//! The mistakes in a document's syntax: what its grammar could not make
//! sense of, narrowed down to what is worth underlining.
//!
//! A tree-sitter tree always covers the whole text. Where the text does not
//! fit the grammar it has `ERROR` nodes around what was left over, and
//! nodes of no length for a token that had to be made up. One bracket that
//! is never closed can put the rest of the file into one `ERROR`, so an
//! error of several lines is not taken as it is: the bracket or the quote
//! that was left open is looked for in it, and the first line will do when
//! there is none.

use std::ops::Range;
use tree_sitter::{Node, Tree};

/// Errors found in a document at most; one with more of them is hardly in
/// the language it is taken for.
pub const MAX_ERRORS: usize = 500;

/// Nodes looked at in a document at most.
const MAX_NODES: usize = 2_000_000;

/// The longest piece of the text that a message quotes, in chars.
const QUOTED: usize = 30;

/// A mistake in the syntax.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyntaxError {
    /// The bytes to underline; never empty in a text that is not.
    pub range: Range<usize>,
    pub kind: ErrorKind,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ErrorKind {
    /// This text does not belong here.
    Unexpected(String),
    /// Something that has to follow the marked text does not.
    Expected(String),
    /// A bracket or a quote without its other half.
    Unclosed(String),
}

impl SyntaxError {
    /// What a tooltip says.
    pub fn message(&self) -> String {
        match &self.kind {
            ErrorKind::Unexpected(what) if what.is_empty() => "Syntax error".into(),
            ErrorKind::Unexpected(what) => format!("Syntax error: unexpected {what}"),
            ErrorKind::Expected(what) => format!("Syntax error: {what} expected"),
            ErrorKind::Unclosed(what) => format!("Syntax error: {what} is never closed"),
        }
    }
}

/// How far a grammar can be trusted to know its language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// What it does not understand is wrong.
    Full,
    /// Correct code can be beyond it (the macros of C, a dialect of SQL):
    /// only brackets and quotes without their other half count, and in C
    /// what clearly lacks its semicolon.
    Careful,
    /// It gives up on correct code too often, or takes any text for
    /// correct.
    No,
}

/// The syntax errors of a tree of `text`, in order.
pub fn errors(tree: &Tree, text: &str) -> Vec<SyntaxError> {
    let mut out = Vec::new();
    if !tree.root_node().has_error() {
        return out;
    }
    let mut cursor = tree.walk();
    let mut left = MAX_NODES;
    'walk: loop {
        let node = cursor.node();
        left -= 1;
        if left == 0 || out.len() >= MAX_ERRORS {
            break;
        }
        if node.is_missing() {
            out.extend(missing(node, text));
        } else {
            let inside = !node.is_error() || in_error(node, text, &mut out);
            if inside && node.has_error() && cursor.goto_first_child() {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    out.sort_by_key(|e| (e.range.start, e.range.end));
    // several for the same place say the same
    out.dedup_by(|b, a| b.range.start < a.range.end || b.range == a.range);
    out
}

/// The bracket that closes `open`.
pub(crate) fn closing(open: &str) -> Option<&'static str> {
    Some(match open {
        "(" | "$(" | "@(" | "<(" | "#(" => ")",
        "[" | "#[" | "?[" => "]",
        "{" | "${" | "#{" | "@{" => "}",
        "[[" => "]]",
        "((" => "))",
        "{|" => "|}",
        "[|" => "|]",
        _ => return None,
    })
}

pub(crate) fn is_closing(kind: &str) -> bool {
    matches!(kind, ")" | "]" | "}" | "]]" | "))" | "|}" | "|]")
}

fn is_quote(kind: &str) -> bool {
    matches!(kind, "\"" | "'" | "`" | "\"\"\"" | "'''")
}

fn quoted(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(QUOTED) {
        Some((at, _)) => format!("`{}…`", line[..at].trim_end()),
        None if line.is_empty() => String::new(),
        None => format!("`{line}`"),
    }
}

/// A token that had to be made up. Its place has no length, so what is
/// before it is marked.
fn missing(node: Node, text: &str) -> Option<SyntaxError> {
    let kind = node.kind();
    // the bracket that it closes, when that is further up
    if let Some(parent) = node.parent() {
        let mut open: Option<Node> = None;
        let mut cursor = parent.walk();
        for c in parent.children(&mut cursor) {
            if c.id() == node.id() || c.start_byte() > node.start_byte() {
                break;
            }
            if !c.is_missing() && closing(c.kind()) == Some(kind) {
                open = Some(c);
            }
        }
        if let Some(open) = open {
            let between = text.get(open.end_byte()..node.start_byte())?;
            if between.trim_end().contains('\n') {
                return Some(SyntaxError {
                    range: open.byte_range(),
                    kind: ErrorKind::Unclosed(quoted(open.kind())),
                });
            }
        }
    }
    let what = if kind.trim().is_empty() {
        "a new line".to_string()
    } else if node.is_named() {
        format!(
            "{} {}",
            article(kind),
            kind.trim_matches('_').replace('_', " ")
        )
    } else {
        format!("`{kind}`")
    };
    Some(SyntaxError {
        range: before(text, node.start_byte())?,
        kind: ErrorKind::Expected(what),
    })
}

fn article(word: &str) -> &'static str {
    if word
        .trim_matches('_')
        .starts_with(['a', 'e', 'i', 'o', 'u'])
    {
        "an"
    } else {
        "a"
    }
}

/// The last char before `at` that is not a space; the first after it at the
/// start of a text.
fn before(text: &str, at: usize) -> Option<Range<usize>> {
    let head = text.get(..at)?;
    let trimmed = head.trim_end();
    if let Some(c) = trimmed.chars().next_back() {
        return Some(trimmed.len() - c.len_utf8()..trimmed.len());
    }
    let (i, c) = text[at..]
        .char_indices()
        .find(|(_, c)| !c.is_whitespace())?;
    Some(at + i..at + i + c.len_utf8())
}

/// Adds what is wrong in an `ERROR` node. True when its children should be
/// looked at too.
fn in_error(node: Node, text: &str, out: &mut Vec<SyntaxError>) -> bool {
    let range = node.byte_range();
    let Some(all) = text.get(range.clone()) else {
        return false;
    };
    let start = range.start + (all.len() - all.trim_start().len());
    let part = all.trim();
    let marked = |out: &mut Vec<SyntaxError>, range: Range<usize>, kind| {
        out.push(SyntaxError { range, kind });
    };
    if part.is_empty() {
        // something is lacking here
        if let Some(range) = before(text, range.start) {
            marked(out, range, ErrorKind::Unexpected(String::new()));
        }
        return false;
    }

    // brackets and quotes without their other half
    let mut open: Vec<Node> = Vec::new();
    let mut stray: Option<Node> = None;
    let mut inner = false;
    let mut cursor = node.walk();
    for c in node.children(&mut cursor) {
        inner |= c.has_error() || c.is_missing();
        let kind = c.kind();
        if is_quote(kind) {
            if open.last().is_some_and(|o| o.kind() == kind) {
                open.pop();
            } else {
                open.push(c);
            }
        } else if closing(kind).is_some() {
            open.push(c);
        } else if is_closing(kind) {
            match open.iter().rposition(|o| closing(o.kind()) == Some(kind)) {
                Some(i) => open.truncate(i),
                None => stray = stray.or(Some(c)),
            }
        }
    }
    let one_line = !part.contains('\n');
    if let Some(last) = open.last() {
        let end = if is_quote(last.kind()) {
            // the string that goes on from there
            let line = text[last.start_byte()..].lines().next().unwrap_or_default();
            last.start_byte() + line.trim_end().len()
        } else {
            last.end_byte()
        };
        marked(
            out,
            last.start_byte()..end.max(last.end_byte()),
            ErrorKind::Unclosed(quoted(last.kind())),
        );
        return inner;
    }
    if one_line {
        marked(
            out,
            start..start + part.len(),
            ErrorKind::Unexpected(quoted(part)),
        );
        return false;
    }
    if let Some(c) = stray {
        marked(out, c.byte_range(), ErrorKind::Unexpected(quoted(c.kind())));
        return inner;
    }
    if !inner {
        let line = part.lines().next().unwrap_or_default().trim_end();
        marked(
            out,
            start..start + line.len(),
            ErrorKind::Unexpected(quoted(line)),
        );
    }
    inner
}

/// The syntax errors of a text whose tree the grammar `name` made, as far as
/// it can be trusted ([`trust`]); those of the scripts and style sheets in
/// an HTML page included.
pub fn check(name: &str, tree: &Tree, text: &str) -> Vec<SyntaxError> {
    let mut found = match trust(name) {
        Trust::Full => errors(tree, text),
        Trust::Careful => unbalanced(tree, text),
        Trust::No => return Vec::new(),
    };
    found.retain(|e| !known_gap(name, text, &e.range));
    if name == "html" {
        embedded(tree, text, &mut found);
        found.sort_by_key(|e| (e.range.start, e.range.end));
        found.truncate(MAX_ERRORS);
    }
    // errors all over: the text is in another language (assembly in a .s
    // file, which Notepad++ takes for R)
    if found.len() > CROWDED && found.len() * 5 > text.lines().take(MAX_ERRORS * 5).count() {
        found.clear();
    }
    found
}

/// Fewer errors than this never mean that the language is wrong.
const CROWDED: usize = 50;

/// Correct code that a grammar is known not to understand. (Found by
/// parsing thousands of files of each language.)
fn known_gap(name: &str, text: &str, range: &Range<usize>) -> bool {
    let what = &text[range.clone()];
    let line = || {
        let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let end = text[range.start..].find('\n');
        &text[start..end.map_or(text.len(), |i| range.start + i)]
    };
    match name {
        // `dyn 'static + Fn()`
        "rust" => what == "dyn",
        "javascript" | "tsx" | "typescript" => {
            // `a ?.5 : b`, `f(): import("x").T<any>;`, `global {`
            let after_question = what.strip_prefix("?.").and_then(|r| r.chars().next());
            after_question.is_some_and(|c| c.is_ascii_digit())
                || what.contains("import(")
                || line().trim_start().starts_with("global {")
                || line().starts_with("export default function(")
        }
        // `url(a.png)`, `(width <= 600px)`
        "css" => {
            let line = line();
            line.contains("url(") || line.contains("<=") || line.contains(">=")
        }
        "xml" => line().contains("<!ENTITY"),
        // a lone `&`, `>` or `<` is text to a browser; `content=0;url=a`
        "html" => {
            what.starts_with(['&', '>', '|', '='])
                || ["<?xml", "<=", "< "].iter().any(|w| what.starts_with(w))
        }
        // a comma may follow the last item
        "jsonc" => what == "," && ends_list(&text[range.end..]),
        // Octave's comments
        "matlab" => text.lines().any(|l| l.trim_start().starts_with('#')),
        _ => false,
    }
}

/// Whether a list ends in JSON `text`, but for comments.
fn ends_list(mut text: &str) -> bool {
    loop {
        text = text.trim_start();
        let after = if text.starts_with("//") {
            text.find('\n')
        } else if text.starts_with("/*") {
            text.find("*/").map(|i| i + 2)
        } else {
            return text.starts_with(['}', ']']);
        };
        match after {
            Some(i) => text = &text[i..],
            None => return false,
        }
    }
}

/// Adds the errors of the `<script>` and `<style>` elements of an HTML page.
fn embedded(tree: &Tree, text: &str, out: &mut Vec<SyntaxError>) {
    let mut parser = crate::Parser::new();
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        let grammar = match node.kind() {
            "script_element" => is_javascript(node, text).then_some("javascript"),
            "style_element" => Some("css"),
            _ => None,
        };
        let content = (0..node.child_count())
            .filter(|_| grammar.is_some())
            .filter_map(|i| node.child(i))
            .find(|c| c.kind() == "raw_text")
            .and_then(|c| Some((c.start_byte(), text.get(c.byte_range())?)));
        if let (Some(grammar), Some((at, inner))) = (grammar, content) {
            let language = crate::grammars::by_name(grammar).map(|g| (g.language)());
            // <% %> and {{ }} are filled in before a browser sees them
            let template = inner.contains("<%") || inner.contains("{{") || inner.contains("{%");
            if language.is_some_and(|l| !template && parser.set_language(&l).is_ok()) {
                if let Some(tree) = parser.parse(inner, None) {
                    let found = errors(&tree, inner).into_iter();
                    let found = found.filter(|e| !known_gap(grammar, inner, &e.range));
                    out.extend(found.map(|e| SyntaxError {
                        range: at + e.range.start..at + e.range.end,
                        kind: e.kind,
                    }));
                }
            }
        }
        if grammar.is_none() && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// Whether a `<script>` holds JavaScript, not a template or data.
fn is_javascript(script: Node, text: &str) -> bool {
    let tag = script.child(0).and_then(|t| text.get(t.byte_range()));
    let tag = tag.unwrap_or_default().to_lowercase();
    let typed = tag.contains("type=") || tag.contains("type =") || tag.contains("lang=");
    !typed || tag.contains("javascript") || tag.contains("module") || tag.contains("jsx")
}

/// The brackets and quotes of a text without their other half, and the
/// semicolons that C lacks, whatever else the grammar does not understand.
fn unbalanced(tree: &Tree, text: &str) -> Vec<SyntaxError> {
    let mut out: Vec<SyntaxError> = Vec::new();
    if !tree.root_node().has_error() {
        return out;
    }
    let mut open: Vec<Node> = Vec::new();
    // what was open at each `#if`: its other branches start from there
    let mut branches: Vec<Vec<Node>> = Vec::new();
    let mut cursor = tree.walk();
    let mut left = MAX_NODES;
    'walk: loop {
        let node = cursor.node();
        left -= 1;
        if left == 0 || out.len() >= MAX_ERRORS {
            // what is open now may be closed further on
            open.clear();
            break;
        }
        let kind = node.kind();
        if node.is_missing() {
            if kind == ";" && lacks_semicolon(node, text) {
                out.extend(missing(node, text));
            }
        } else if node.child_count() == 0 {
            // in an error an `#else` is a directive like any other
            let word = match kind {
                "preproc_directive" => text.get(node.byte_range()).unwrap_or(kind).trim(),
                _ => kind,
            };
            if closing(kind).is_some() {
                open.push(node);
            } else if is_closing(kind) {
                match open.iter().rposition(|o| closing(o.kind()) == Some(kind)) {
                    Some(i) => out.extend(open.drain(i..).skip(1).map(unclosed)),
                    None => out.push(SyntaxError {
                        range: node.byte_range(),
                        kind: ErrorKind::Unexpected(quoted(kind)),
                    }),
                }
            } else if matches!(word, "#if" | "#ifdef" | "#ifndef") {
                branches.push(open.clone());
            } else if matches!(word, "#else" | "#elif" | "#elifdef" | "#elifndef") {
                if let Some(b) = branches.last() {
                    open.clone_from(b);
                }
            } else if word == "#endif" {
                branches.pop();
            }
        }
        // a bracket in a string is text, even where the grammar looks into it
        let words = ["string", "str_lit", "char_lit", "comment", "regex"];
        let inside = !words.iter().any(|w| kind.contains(w));
        if inside && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    out.extend(open.into_iter().map(unclosed));
    out.sort_by_key(|e| (e.range.start, e.range.end));
    out.truncate(MAX_ERRORS);
    out
}

fn unclosed(open: Node) -> SyntaxError {
    SyntaxError {
        range: open.byte_range(),
        kind: ErrorKind::Unclosed(quoted(open.kind())),
    }
}

/// Whether a semicolon that C's grammar made up is really lacking: not
/// after what can be a macro, and only at the end of a line.
fn lacks_semicolon(node: Node, text: &str) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let clear = match parent.kind() {
        "return_statement" | "break_statement" | "continue_statement" | "goto_statement" => true,
        "expression_statement" => parent
            .child(0)
            .is_some_and(|e| matches!(e.kind(), "assignment_expression" | "update_expression")),
        _ => false,
    };
    let after = text.get(node.start_byte()..).unwrap_or_default();
    let ends = after.lines().next().is_none_or(|l| l.trim().is_empty());
    clear && ends
}

/// How far grammar `name` can be trusted. Decided by parsing correct files
/// of each language: with [`Trust::Full`] next to none has an error.
pub fn trust(name: &str) -> Trust {
    match name {
        "ada" | "bash" | "cmake" | "csharp" | "css" | "dart" | "elixir" | "erlang" | "go"
        | "haskell" | "html" | "java" | "javascript" | "json" | "jsonc" | "lua" | "ocaml"
        | "php" | "php_only" | "properties" | "python" | "r" | "ruby" | "rust" | "scala"
        | "swift" | "toml" | "tsx" | "typescript" | "xml" | "yaml" | "zig" => Trust::Full,
        // text, or checked by the engine that nex-lsp has built in
        "asm" | "batch" | "diff" | "ini" | "jsdoc" | "make" | "markdown" | "markdown-inline"
        | "regex" | "rst" | "sas" | "typst" => Trust::No,
        // too far from the dialects that are written (FORTRAN 77, the
        // directives of Lisp's `format`)
        "commonlisp" | "fortran" => Trust::No,
        // c, cpp, d, gdscript, matlab, objc, pascal, powershell, scheme, sql,
        // vhdl; and an extension's, which nobody has tried
        _ => Trust::Careful,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(grammar: &str, text: &str) -> Vec<(String, String)> {
        let g = crate::grammars::by_name(grammar).unwrap();
        let mut parser = crate::Parser::new();
        parser.set_language(&(g.language)()).unwrap();
        let tree = parser.parse(text, None).unwrap();
        check(g.name, &tree, text)
            .iter()
            .map(|e| (text[e.range.clone()].to_string(), e.message()))
            .collect()
    }

    /// The first mistake: the text it marks and what it says.
    fn first(grammar: &str, text: &str) -> (String, String) {
        let all = found(grammar, text);
        all.first()
            .cloned()
            .unwrap_or_else(|| panic!("{grammar}: nothing in {text:?}"))
    }

    #[test]
    fn a_bracket_left_open_is_what_is_marked() {
        let unclosed = |b: &str| {
            (
                b.to_string(),
                format!("Syntax error: `{b}` is never closed"),
            )
        };
        for (grammar, text, bracket) in [
            ("rust", "fn a() {\n    b();\n\nfn c() {}\n", "{"),
            ("javascript", "function a() {\n  b();\n\nlet x = 1;\n", "{"),
            (
                "c",
                "int a(void) {\n  b();\n\nint c(void) { return 1; }\n",
                "{",
            ),
            ("cpp", "class A {\n  int b;\n\nint c() { return 1; }\n", "{"),
            ("java", "class A {\n  void b() {\n  }\n", "{"),
            ("json", "{\n  \"a\": 1\n", "{"),
            ("sql", "SELECT a FROM b WHERE (c = 1;\n", "("),
        ] {
            assert_eq!(first(grammar, text), unclosed(bracket), "{grammar}");
        }
    }

    #[test]
    fn mistakes_are_found_in_most_languages() {
        for (grammar, text) in [
            ("ada", "procedure A is\nbegin\n  null\nend A;\n"),
            ("bash", "if true; then\n  echo a\n"),
            ("cmake", "set(A 1\n"),
            ("csharp", "class A { void B() { int c = ; } }\n"),
            ("css", "a { color: red; \n"),
            ("dart", "void main() { var a = ; }\n"),
            ("elixir", "defmodule A do\n  def b(, do: 1\nend\n"),
            ("erlang", "-module(a).\nb() -> (1.\n"),
            ("go", "package a\nfunc b() { c := }\n"),
            ("haskell", "a = (1 + \n"),
            ("html", "<p title=\"a>b</p>\n"),
            ("java", "class A { int b = ; }\n"),
            ("json", "{ \"a\": 1 \"b\": 2 }\n"),
            ("lua", "local a = = 1\n"),
            ("ocaml", "let a = (1 +\n"),
            ("pascal", "begin a := (1; end.\n"),
            ("php", "<?php\n$a = ;\n"),
            ("powershell", "function A { Write-Host 'b'\n"),
            ("python", "def a(:\n    pass\n"),
            ("r", "a <- c(1, 2\n"),
            ("ruby", "def a\n  b(\nend\n"),
            ("rust", "fn a() { let b = ; }\n"),
            ("scala", "object A { val b = }\n"),
            ("scheme", "(define (a b) (+ b 1)\n"),
            ("swift", "func a() { let b = }\n"),
            ("toml", "a = \n"),
            ("tsx", "const a = <div><b></div>;\n"),
            ("typescript", "let a: = 1;\n"),
            ("xml", "<a><b></a>\n"),
            ("yaml", "a: [1, 2\nb: 3\n"),
            ("zig", "const a = ;\n"),
        ] {
            let (marked, _) = first(grammar, text);
            assert!(!marked.trim().is_empty(), "{grammar}: {marked:?}");
        }
    }

    #[test]
    fn what_is_lacking_is_named() {
        let semicolon = "Syntax error: `;` expected".to_string();
        let c = "int a(void) {\n  b = 1\n  return b;\n}\n";
        assert_eq!(first("c", c), ("1".into(), semicolon));
        let (marked, says) = first("python", "a = 1 +* 2\n");
        assert_eq!(
            (&*marked, &*says),
            ("a = 1 +* 2", "Syntax error: unexpected `a = 1 +* 2`")
        );
    }

    /// Code that is right, though a grammar trips over some of it.
    #[test]
    fn correct_code_has_no_mistakes() {
        for (grammar, text) in [
            (
                "c",
                "EXPORT int a(void);\nDEFINE(b)\nstatic STACK_OF(X) *c;\n",
            ),
            (
                "cpp",
                "#ifdef A\nvoid f() {\n#else\nvoid g() {\n#endif\n}\nchar b = '{'; // (\n",
            ),
            ("rust", "fn a(f: Box<dyn 'static + Fn()>) {}\n"),
            ("css", "a { b: url(#c); d: url(../e.png); }\n"),
            ("jsonc", "{ \"a\": [1, 2,], // b\n}\n"),
            (
                "html",
                "<p>a & b > c</p><script>let a = b ?.5 : 1;</script>\n",
            ),
            (
                "html",
                "<script type=\"text/x-template\">{{ a }} {</script>\n",
            ),
            ("sql", "CREATE OR REPLACE PACKAGE BODY a AS b := 1;\n"),
            ("matlab", "## Octave's (\na = 1;\n"),
            ("markdown", "a ( b { \"\n"),
        ] {
            assert_eq!(found(grammar, text), [], "{grammar}: {text}");
        }
    }

    #[test]
    fn scripts_and_styles_of_a_page_are_checked() {
        let text = "<style>a { b: c;</style>\n<p>é</p>\n<script>\nlet d = ;\n</script>\n";
        let marked: Vec<String> = found("html", text).into_iter().map(|f| f.0).collect();
        assert_eq!(marked.len(), 2, "{marked:?}");
        assert!("let d = ;".contains(&marked[1]), "{marked:?}");
    }

    #[test]
    fn a_text_in_another_language_has_none() {
        let assembly = "\tmovq\t%rsp, (%rbp)\n\t.cfi_def_cfa 6, 16\n".repeat(200);
        assert_eq!(found("python", &assembly), []);
    }

    #[test]
    fn an_empty_or_cut_text_is_no_trouble() {
        let text = "fn é(a: &str) -> [u8; 2] { let s = \"ü\"; if a { b(); } }\n";
        for g in crate::grammars::all() {
            for (i, _) in text.char_indices() {
                for e in found(g.name, &text[..i]) {
                    assert!(!e.0.is_empty());
                }
            }
        }
    }
}
