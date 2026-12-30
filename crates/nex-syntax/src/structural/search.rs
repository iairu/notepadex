//! Finds a pattern in a syntax tree.

use super::pattern::{gap_text, PNode, Pattern};
use super::remembered;
use crate::Parser;
use std::ops::Range;
use tree_sitter::Node;

/// Steps spent on trying one place: several `$$$` among thousands of
/// siblings could otherwise take minutes.
const MAX_STEPS: usize = 200_000;

/// What a metavariable stands for in a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub name: String,
    /// Bytes of the text; none for a `$$$NAME` that is nothing.
    pub range: Option<Range<usize>>,
    /// The kind of its node in the grammar (`identifier`); empty for
    /// `$$$NAME`.
    pub kind: String,
    /// Starts of the lines of it that begin inside a string: they are
    /// never indented anew.
    pub(crate) in_string: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// Bytes of the text.
    pub range: Range<usize>,
    pub captures: Vec<Capture>,
}

/// The matches of a text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// In document order, outer ones before those inside them.
    pub matches: Vec<Match>,
    /// Places given up on, as trying them took too long.
    pub given_up: usize,
}

type Env<'p, 't> = Vec<(&'p str, Vec<Node<'t>>)>;

struct Matcher<'s> {
    text: &'s str,
    steps: usize,
}

fn is_comment(n: Node) -> bool {
    n.kind().contains("comment")
}

/// Nodes that may be there without being in the pattern.
fn optional(n: Node) -> bool {
    !n.is_named() || is_comment(n) || n.byte_range().is_empty()
}

fn children(n: Node) -> Vec<Node> {
    let mut cursor = n.walk();
    n.children(&mut cursor).collect()
}

impl<'s> Matcher<'s> {
    fn text_of(&self, n: Node) -> &'s str {
        &self.text[n.byte_range()]
    }

    /// The same code, whatever its white space and comments.
    fn same(&self, a: Node, b: Node) -> bool {
        if a.kind() != b.kind() {
            return false;
        }
        if self.text_of(a) == self.text_of(b) {
            return true;
        }
        let (mut x, mut y) = (children(a), children(b));
        x.retain(|n| !is_comment(*n));
        y.retain(|n| !is_comment(*n));
        !x.is_empty()
            && x.len() == y.len()
            && gap_text(a, self.text, |r| self.text[r].into())
                == gap_text(b, self.text, |r| self.text[r].into())
            && x.iter().zip(&y).all(|(a, b)| self.same(*a, *b))
    }

    /// Remembers what `name` stands for, unless it stands for other code.
    fn bind<'p, 't>(&self, env: &mut Env<'p, 't>, name: &'p str, nodes: &[Node<'t>]) -> bool {
        if !remembered(name) {
            return true;
        }
        if let Some((_, old)) = env.iter().find(|(n, _)| *n == name) {
            return old.len() == nodes.len()
                && old.iter().zip(nodes).all(|(a, b)| self.same(*a, *b));
        }
        env.push((name, nodes.to_vec()));
        true
    }

    fn node<'p, 't>(&mut self, p: &'p PNode, n: Node<'t>, env: &mut Env<'p, 't>) -> bool {
        self.steps += 1;
        match p {
            PNode::One { name, tokens } => {
                (*tokens && !n.byte_range().is_empty() || !optional(n))
                    && self.bind(env, name, &[n])
            }
            PNode::Many { .. } => false,
            PNode::Leaf { kind, text } => {
                n.kind() == *kind && n.child_count() == 0 && self.text_of(n) == text
            }
            PNode::Node {
                kind,
                gap,
                children: ps,
            } => {
                n.kind() == *kind
                    && n.child_count() > 0
                    && self.siblings(ps, &children(n), env, true).is_some()
                    && gap_text(n, self.text, |r| self.text[r].into()) == *gap
            }
        }
    }

    /// Matches siblings from the start of `ns`, all of them when `whole`.
    /// Returns how many were used.
    fn siblings<'p, 't>(
        &mut self,
        ps: &'p [PNode],
        ns: &[Node<'t>],
        env: &mut Env<'p, 't>,
        whole: bool,
    ) -> Option<usize> {
        if self.steps > MAX_STEPS {
            return None;
        }
        let Some((p, rest)) = ps.split_first() else {
            return (!whole || ns.iter().all(|n| optional(*n))).then_some(0);
        };
        let known = env.len();
        if let PNode::Many { name, after_comma } = p {
            // the fewest nodes first; all that is left when nothing follows
            let from = if rest.is_empty() { ns.len() } else { 0 };
            for taken in from..=ns.len() {
                self.steps += 1;
                let mut mine = &ns[..taken];
                let comma = |n: &Node| n.kind() == "," || n.byte_range().is_empty();
                while *after_comma && mine.first().is_some_and(comma) {
                    mine = &mine[1..];
                }
                while mine.last().is_some_and(comma) {
                    mine = &mine[..mine.len() - 1];
                }
                if self.bind(env, name, mine) {
                    if let Some(n) = self.siblings(rest, &ns[taken..], env, whole) {
                        return Some(taken + n);
                    }
                }
                env.truncate(known);
                if self.steps > MAX_STEPS {
                    return None;
                }
            }
            return None;
        }
        for (i, n) in ns.iter().enumerate() {
            if self.node(p, *n, env) {
                if let Some(used) = self.siblings(rest, &ns[i + 1..], env, whole) {
                    return Some(i + 1 + used);
                }
            }
            env.truncate(known);
            if !optional(*n) {
                return None;
            }
        }
        None
    }
}

fn is_name(kind: &str) -> bool {
    kind.contains("identifier")
}

impl Pattern {
    /// Finds the pattern in `text`, parsed with `parser` (set to the
    /// language the pattern was compiled for).
    pub fn find(&self, parser: &mut Parser, text: &str) -> Found {
        match parser.parse(text, None) {
            Some(tree) => self.find_in(tree.root_node(), text),
            None => Found::default(),
        }
    }

    /// Finds the pattern in a tree of `text`.
    pub fn find_in(&self, root: Node, text: &str) -> Found {
        let mut out = Found::default();
        let mut m = Matcher { text, steps: 0 };
        let mut cursor = root.walk();
        'walk: loop {
            self.at(cursor.node(), &mut m, &mut out);
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
        out.matches
            .sort_by_key(|m| (m.range.start, std::cmp::Reverse(m.range.end)));
        out.matches.dedup_by(|b, a| a.range == b.range);
        out
    }

    /// The matches that are `node`, or siblings in it.
    fn at(&self, node: Node, m: &mut Matcher, out: &mut Found) {
        for reading in &self.readings {
            let mut env = Env::new();
            m.steps = 0;
            if let [one] = reading.as_slice() {
                let hit = match one {
                    // a name on its own: whatever it names
                    PNode::Leaf { kind, text } if is_name(kind) => {
                        is_name(node.kind()) && m.text_of(node) == text && node.child_count() == 0
                    }
                    PNode::Leaf { kind, .. } | PNode::Node { kind, .. } => {
                        node.kind() == *kind && m.node(one, node, &mut env)
                    }
                    _ => false,
                };
                if hit {
                    out.matches.push(made(reading, &[node], env, m.text));
                }
                out.given_up += usize::from(m.steps > MAX_STEPS);
                continue;
            }
            if (node.child_count() as usize) < reading.len().min(2) {
                continue;
            }
            let ns = children(node);
            let anywhere = !matches!(reading[0], PNode::Many { .. });
            let mut i = 0;
            while i < ns.len() {
                env.clear();
                m.steps = 0;
                // from a node that is the first one itself, not one before it
                let starts = !anywhere || m.node(&reading[0], ns[i], &mut env);
                env.clear();
                let used = starts
                    .then(|| m.siblings(reading, &ns[i..], &mut env, false))
                    .flatten();
                out.given_up += usize::from(m.steps > MAX_STEPS);
                match used {
                    Some(used) if used > 0 => {
                        let env = std::mem::take(&mut env);
                        out.matches
                            .push(made(reading, &ns[i..i + used], env, m.text));
                        i += used;
                    }
                    _ => i += 1,
                }
                if !anywhere {
                    break;
                }
            }
        }
    }
}

/// Where `node` ends without the comma or semicolon that is part of it but
/// not of the pattern (the `,` after an arm of a Rust `match`): replacing
/// the node must leave that.
fn end_of(p: &PNode, node: Node) -> usize {
    let PNode::Node { children: ps, .. } = p else {
        return node.end_byte();
    };
    let ns = children(node);
    match ns.as_slice() {
        [.., before, last]
            if matches!(last.kind(), "," | ";")
                && !matches!(ps.last(), Some(PNode::Leaf { kind, .. }) if kind == last.kind()) =>
        {
            before.end_byte()
        }
        _ => node.end_byte(),
    }
}

fn made(reading: &[PNode], nodes: &[Node], env: Env, text: &str) -> Match {
    let span = |n: &[Node]| Some(n.first()?.start_byte()..n.last()?.end_byte());
    let mut range = span(nodes).unwrap_or(0..0);
    if let (Some(p), Some(n)) = (reading.last(), nodes.last()) {
        range.end = end_of(p, *n);
    }
    Match {
        range,
        captures: env
            .into_iter()
            .map(|(name, nodes)| Capture {
                name: name.to_string(),
                range: span(&nodes),
                kind: match nodes.as_slice() {
                    [n] => n.kind().to_string(),
                    _ => String::new(),
                },
                in_string: nodes.iter().flat_map(|n| string_lines(*n, text)).collect(),
            })
            .collect(),
    }
}

/// The starts of the lines of `node` that begin inside a string.
fn string_lines(node: Node, text: &str) -> Vec<usize> {
    let r = node.byte_range();
    text[r.clone()]
        .match_indices('\n')
        .map(|(i, _)| r.start + i + 1)
        .filter(|&at| {
            let mut n = node.descendant_for_byte_range(at, at);
            while let Some(x) = n {
                let k = x.kind();
                if x.start_byte() < at
                    && x.end_byte() >= at
                    && (k.contains("string") || k.contains("heredoc") || k.contains("raw_text"))
                {
                    return true;
                }
                if x == node {
                    break;
                }
                n = x.parent();
            }
            false
        })
        .collect()
}
