//! Turns a pattern into the syntax tree it stands for.
//!
//! No grammar knows `$NAME`, so each metavariable is parsed as a stand-in
//! that is valid code where it is: a name mostly, but `name: name` among
//! the fields of a struct, or a string among the keys of JSON. And a piece
//! of code may only be valid inside other code (`case 1:`, a method, a CSS
//! declaration), so it is tried in the surroundings its language has. All
//! readings without a syntax error count: `Vec<$T>` is a type.

use super::{pieces, remembered, Arity, Piece};
use crate::Parser;
use std::ops::Range;
use tree_sitter::{Node, Tree};

/// A node of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PNode {
    /// `$A` or `$$A`.
    One {
        name: String,
        tokens: bool,
    },
    /// `$$$A`; `after_comma`: a comma came before it in the pattern.
    Many {
        name: String,
        after_comma: bool,
    },
    Leaf {
        kind: String,
        text: String,
    },
    Node {
        kind: String,
        /// The text of the node that is in none of its children (the
        /// content of a string, in some grammars).
        gap: String,
        children: Vec<PNode>,
    },
}

/// A compiled pattern, for one grammar.
#[derive(Debug, Clone)]
pub struct Pattern {
    /// What the pattern can be read as: sibling nodes, usually one.
    pub(crate) readings: Vec<Vec<PNode>>,
    vars: Vec<(String, bool)>,
}

/// What a metavariable is parsed as, the first that makes valid code.
/// `~` is a name, `^` one with a capital.
const STAND_INS: &[&str] = &[
    "~", "^", "$~", "\"~\"", "~;", "~: ~", "~ ~", "\"~\": 0", "@~", "0", "~: 0;", "~=\"~\"", "<~/>",
];

/// Stand-ins of `$$OP`: each may make another kind of node.
const OPERATORS: &[&str] = &["+", "==", "&&", "=", "+=", ".", "and"];

/// The surroundings a piece of code is tried in.
fn surroundings(grammar: &str) -> Vec<(&'static str, &'static str)> {
    let own: &[(&str, &str)] = match grammar {
        "rust" => &[
            ("fn f(){", "}"),
            ("fn f(){let _=", ";}"),
            ("type T=", ";"),
            ("fn f(){match x{", "}}"),
            ("fn f(){let ", "=x;}"),
            ("struct S{", "}"),
            ("enum E{", "}"),
            ("impl S{", "}"),
        ],
        "javascript" | "tsx" | "typescript" => &[
            ("(", ")"),
            ("class C{", "}"),
            ("switch(x){", "}"),
            ("type T=", ";"),
            ("interface I{", "}"),
        ],
        "c" | "cpp" | "objc" => {
            // at the top level a call reads as a declaration
            return vec![
                ("void f(){", "}"),
                ("void f(){", ";}"),
                ("void f(){x=", ";}"),
                ("void f(){switch(x){", "}}"),
                ("", ""),
                ("struct S{", "};"),
                ("enum E{", "};"),
            ];
        }
        "java" | "csharp" => &[
            ("class C{void f(){", "}}"),
            ("class C{void f(){", ";}}"),
            ("class C{void f(){x=", ";}}"),
            ("class C{void f(){switch(x){", "}}}"),
            ("class C{", "}"),
        ],
        "dart" | "d" => &[("void f(){", "}"), ("void f(){", ";}"), ("class C{", "}")],
        "scala" | "swift" => &[("class C{", "}")],
        "go" => &[
            ("package p\nfunc f(){", "}"),
            ("package p\nvar x=", "\n"),
            ("package p\nvar x ", "\n"),
            ("package p\ntype T struct{", "}"),
            ("package p\nfunc f(){switch x{", "}}"),
        ],
        "python" | "gdscript" => &[
            ("x=", ""),
            ("f(", ")"),
            ("{", "}"),
            ("", "\ndef f():pass"),
            ("try:\n pass\n", ""),
        ],
        "php" => &[("<?php ", ""), ("<?php ", ";"), ("<?php class C{", "}")],
        "php_only" => &[("class C{", "}")],
        "ruby" => &[("f(", ")"), ("class C\n", "\nend")],
        "css" => &[("a{", "}"), ("a{", ";}"), ("a{b:", ";}")],
        "json" | "jsonc" => &[("{", "}"), ("[", "]")],
        "lua" => &[("x=", ""), ("x={", "}")],
        "zig" => &[("fn f() void {", "}"), ("const x=", ";")],
        "haskell" => &[("x = ", "")],
        "ocaml" => &[("let x = ", "")],
        "erlang" => &[("f() -> ", ".")],
        "sql" => &[("select ", ""), ("select a from b where ", "")],
        "powershell" => &[("$x=", "")],
        _ => &[],
    };
    let mut out = vec![("", ""), ("", ";")];
    out.extend_from_slice(own);
    out
}

/// Nodes that only hold a list: `$A` in one is one of its nodes, and the
/// nodes of a pattern that make up a whole one can be anywhere in another.
pub(crate) fn is_list(node: Node) -> bool {
    node.parent().is_none()
        || matches!(
            node.kind(),
            "statement_list"
                | "statements"
                | "body_statement"
                | "expression_list"
                | "argument_list"
                | "arguments"
                | "declarations"
        ) && node.child(0).is_some_and(|c| c.is_named())
        // the block of Python, which has no braces
        || node.kind() == "block" && node.child(0).is_some_and(|c| c.is_named())
}

/// The text of `node` that is in none of its children.
pub(crate) fn gap_text(node: Node, text: &str, own: impl Fn(Range<usize>) -> String) -> String {
    let mut at = node.start_byte();
    let mut out = String::new();
    let mut cursor = node.walk();
    // white space counts in a string only
    let exact = node.kind().contains("string");
    let mut add = |a: usize, b: usize| {
        let Some(gap) = text.get(a..b) else { return };
        if exact || !gap.trim().is_empty() {
            let gap = own(a..b);
            out.push_str(if exact { &gap } else { gap.trim() });
        }
    };
    for c in node.children(&mut cursor) {
        add(at, c.start_byte());
        at = at.max(c.end_byte());
    }
    add(at, node.end_byte());
    out
}

/// The code a pattern is parsed as.
struct Code {
    text: String,
    /// Where the pattern is in it.
    range: Range<usize>,
    /// Where each metavariable is.
    vars: Vec<Range<usize>>,
}

struct Compiler<'p> {
    pieces: &'p [Piece],
    vars: Vec<(Arity, &'p str)>,
    /// The character before each metavariable, spaces aside.
    after: Vec<char>,
}

impl Compiler<'_> {
    fn code(&self, around: (&str, &str), stand_ins: &[&str]) -> Code {
        let mut text = around.0.to_string();
        let mut vars = Vec::new();
        for p in self.pieces {
            match p {
                Piece::Text(t) => text.push_str(t),
                Piece::Var(..) => {
                    let i = vars.len();
                    let start = text.len();
                    text.push_str(
                        &stand_ins[i]
                            .replace('~', &format!("nx{i}x"))
                            .replace('^', &format!("Nx{i}x")),
                    );
                    vars.push(start..text.len());
                }
            }
        }
        let range = around.0.len()..text.len();
        text.push_str(around.1);
        Code { text, range, vars }
    }

    /// The pattern's own text of a range of the code: its metavariables
    /// as they were written.
    fn own_text(&self, code: &Code, range: Range<usize>) -> String {
        let mut out = String::new();
        let mut at = range.start;
        for (i, v) in code.vars.iter().enumerate() {
            if v.start >= at && v.end <= range.end {
                out.push_str(&code.text[at..v.start]);
                let (arity, name) = self.vars[i];
                out.push_str(match arity {
                    Arity::One => "$",
                    Arity::Any => "$$",
                    Arity::Many => "$$$",
                });
                out.push_str(name);
                at = v.end;
            }
        }
        out.push_str(&code.text[at..range.end]);
        out
    }

    /// How bad a reading is: its syntax errors, then the metavariables
    /// that did not become nodes.
    fn score(&self, code: &Code, tree: &Tree) -> (usize, usize) {
        let mut errors = 0;
        let root = tree.root_node();
        if root.has_error() {
            let mut cursor = root.walk();
            let mut down = true;
            loop {
                let n = cursor.node();
                if down && (n.is_error() || n.is_missing()) {
                    errors += 1;
                }
                if down && n.has_error() && cursor.goto_first_child() {
                    continue;
                }
                if cursor.goto_next_sibling() {
                    down = true;
                } else if cursor.goto_parent() {
                    down = false;
                } else {
                    break;
                }
            }
            errors = errors.max(1);
        }
        let lost = code
            .vars
            .iter()
            .filter(|v| {
                root.descendant_for_byte_range(v.start, v.end)
                    .is_none_or(|n| n.byte_range() != **v)
            })
            .count();
        (errors, lost)
    }

    /// The stand-ins that make the best code in these surroundings.
    fn best(
        &self,
        parser: &mut Parser,
        around: (&str, &str),
        operator: &'static str,
    ) -> Option<(usize, Code, Tree)> {
        let mut attempt = |chosen: &[&str]| {
            let code = self.code(around, chosen);
            let tree = parser.parse(&code.text, None)?;
            Some((self.score(&code, &tree), code, tree))
        };
        // most blocks hold statements and most parameters have types, and
        // several wrong stand-ins hide what one right one would do
        let mut start: Option<(_, Vec<&str>)> = None;
        for (statement, parameter) in [("~", "~"), ("~;", "~"), ("~;", "~ ~"), ("~;", "~: ~")] {
            let chosen: Vec<&str> = self
                .vars
                .iter()
                .zip(&self.after)
                .map(|((a, _), after)| match (a, after) {
                    (Arity::Any, _) => operator,
                    (Arity::Many, '{' | '}' | ';' | '\n') => statement,
                    (Arity::Many, '(') => parameter,
                    _ => STAND_INS[0],
                })
                .collect();
            let a = attempt(&chosen)?;
            if start
                .as_ref()
                .is_none_or(|(b, _): &(((usize, usize), _, _), _)| a.0 < b.0)
            {
                start = Some((a, chosen));
            }
        }
        let (mut best, mut chosen) = start?;
        for _ in 0..2 {
            for i in 0..chosen.len() {
                if best.0 == (0, 0) || self.vars[i].0 == Arity::Any {
                    continue;
                }
                for s in STAND_INS {
                    let before = std::mem::replace(&mut chosen[i], s);
                    match attempt(&chosen) {
                        Some(a) if a.0 < best.0 => best = a,
                        _ => chosen[i] = before,
                    }
                }
            }
        }
        let ((errors, lost), code, tree) = best;
        (errors == 0).then_some((lost, code, tree))
    }

    fn var_at(&self, code: &Code, range: Range<usize>) -> Option<(Arity, &str)> {
        let i = code.vars.iter().position(|v| *v == range)?;
        Some(self.vars[i])
    }

    /// The nodes the pattern is, in its code; none when it is only parts
    /// of nodes there.
    fn reading(&self, code: &Code, tree: &Tree) -> Option<Vec<PNode>> {
        let node = tree
            .root_node()
            .descendant_for_byte_range(code.range.start, code.range.end)?;
        if node.byte_range() == code.range && !is_list(node) {
            return Some(vec![self.build(code, node)]);
        }
        let mut cursor = node.walk();
        let nodes: Vec<Node> = node
            .children(&mut cursor)
            .filter(|c| c.start_byte() < code.range.end && c.end_byte() > code.range.start)
            .collect();
        let (first, last) = (nodes.first()?, nodes.last()?);
        if first.start_byte() != code.range.start || last.end_byte() != code.range.end {
            return None;
        }
        // text that is no node (some grammars leave out what they skip)
        let mut at = code.range.start;
        for n in &nodes {
            if !code.text[at..n.start_byte()].trim().is_empty() {
                return None;
            }
            at = n.end_byte();
        }
        Some(self.siblings(code, nodes))
    }

    fn siblings<'t>(&self, code: &Code, nodes: impl IntoIterator<Item = Node<'t>>) -> Vec<PNode> {
        let mut out: Vec<PNode> = Vec::new();
        let is_comma = |p: &PNode| matches!(p, PNode::Leaf { kind, .. } if kind == ",");
        for n in nodes {
            // line ends that are tokens (Go) say nothing
            let blank = !n.is_named() && code.text[n.byte_range()].trim().is_empty();
            if n.byte_range().is_empty() || blank {
                continue;
            }
            let mut p = self.build(code, n);
            // `f($A, $$$)` is f(x) too: the comma goes with what may be none
            if let PNode::Many { after_comma, .. } = &mut p {
                if out.last().is_some_and(is_comma) {
                    out.pop();
                    *after_comma = true;
                }
            }
            if is_comma(&p) && matches!(out.last(), Some(PNode::Many { .. })) {
                continue;
            }
            out.push(p);
        }
        out
    }

    fn build(&self, code: &Code, node: Node) -> PNode {
        if let Some((arity, name)) = self.var_at(code, node.byte_range()) {
            if !is_list(node) {
                let name = name.to_string();
                return match arity {
                    Arity::Many => PNode::Many {
                        name,
                        after_comma: false,
                    },
                    a => PNode::One {
                        name,
                        tokens: a == Arity::Any,
                    },
                };
            }
        }
        if node.child_count() == 0 {
            return PNode::Leaf {
                kind: node.kind().to_string(),
                text: self.own_text(code, node.byte_range()),
            };
        }
        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        PNode::Node {
            kind: node.kind().to_string(),
            gap: gap_text(node, &code.text, |r| self.own_text(code, r)),
            children: self.siblings(code, children),
        }
    }
}

impl Pattern {
    /// Compiles `source` with `parser`, which is set to the language of
    /// the built-in grammar called `grammar` (or an extension's).
    pub fn compile(parser: &mut Parser, grammar: &str, source: &str) -> Result<Pattern, String> {
        let source = source.trim().replace("\r\n", "\n");
        if source.is_empty() {
            return Err("The pattern is empty".into());
        }
        let pieces = pieces(&source);
        let vars: Vec<(Arity, &str)> = pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Var(a, n) => Some((*a, n.as_str())),
                Piece::Text(_) => None,
            })
            .collect();
        for (i, (a, n)) in vars.iter().enumerate() {
            let many = *a == Arity::Many;
            if remembered(n)
                && vars[..i]
                    .iter()
                    .any(|(b, m)| m == n && (*b == Arity::Many) != many)
            {
                return Err(format!("{n} is both ${n} and $$${n}"));
            }
        }
        let mut after = Vec::new();
        let mut last = ' ';
        for p in &pieces {
            match p {
                Piece::Text(t) => {
                    last = t
                        .trim_end_matches([' ', '\t'])
                        .chars()
                        .last()
                        .unwrap_or(last);
                }
                Piece::Var(..) => {
                    after.push(last);
                    last = '$';
                }
            }
        }
        let c = Compiler {
            pieces: &pieces,
            vars,
            after,
        };
        let operators = if c.vars.iter().any(|(a, _)| *a == Arity::Any) {
            OPERATORS
        } else {
            &OPERATORS[..1]
        };
        let mut found: Vec<(usize, Vec<PNode>)> = Vec::new();
        for around in surroundings(grammar) {
            for op in operators {
                let Some((lost, code, tree)) = c.best(parser, around, op) else {
                    continue;
                };
                if let Some(nodes) = c.reading(&code, &tree).filter(|n| !n.is_empty()) {
                    if !found.iter().any(|(_, n)| *n == nodes) {
                        found.push((lost, nodes));
                    }
                }
            }
        }
        // the readings in which the most metavariables are nodes
        let least = found.iter().map(|(l, _)| *l).min();
        let readings: Vec<Vec<PNode>> = found
            .into_iter()
            .filter(|(l, _)| Some(*l) == least)
            .map(|(_, n)| n)
            .collect();
        if readings.is_empty() {
            return Err("The pattern is not complete code of the language".into());
        }
        let anything = |n: &[PNode]| {
            !n.iter()
                .any(|p| matches!(p, PNode::Leaf { .. } | PNode::Node { .. }))
        };
        if readings.iter().any(|r| anything(r)) {
            return Err("The pattern matches everything: write some code around it".into());
        }
        let mut names: Vec<(String, bool)> = Vec::new();
        for r in &readings {
            collect_names(r, &mut names);
        }
        Ok(Pattern {
            readings,
            vars: names,
        })
    }

    /// The metavariables that are remembered, and whether each stands for
    /// any number of nodes. Those in a string or part of a name are text,
    /// and not among them.
    pub fn vars(&self) -> &[(String, bool)] {
        &self.vars
    }

    /// Whether `text` can hold a match, by the names and strings of the
    /// pattern: what lets most files of a project go unparsed.
    pub fn may_match(&self, text: &str) -> bool {
        fn all_in(nodes: &[PNode], text: &str) -> bool {
            nodes.iter().all(|n| match n {
                PNode::Leaf { text: t, .. } => t.len() < 2 || text.contains(t.as_str()),
                PNode::Node { children, .. } => all_in(children, text),
                _ => true,
            })
        }
        self.readings.iter().any(|r| all_in(r, text))
    }
}

fn collect_names(nodes: &[PNode], out: &mut Vec<(String, bool)>) {
    for n in nodes {
        let (name, many) = match n {
            PNode::One { name, .. } => (name, false),
            PNode::Many { name, .. } => (name, true),
            PNode::Node { children, .. } => {
                collect_names(children, out);
                continue;
            }
            PNode::Leaf { .. } => continue,
        };
        if remembered(name) && !out.iter().any(|(n, _)| n == name) {
            out.push((name.clone(), many));
        }
    }
}
