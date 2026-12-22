//! Structural search and replace: code found by its syntax instead of its
//! text, as ast-grep does.
//!
//! A pattern is a piece of code in the document's language with
//! *metavariables* in it:
//!
//! * `$NAME` stands for any one node (an expression, a name, a statement);
//!   used twice, both must be the same code;
//! * `$$$NAME` (or `$$$`) for any number of them, none included: the
//!   arguments of a call, the statements of a block;
//! * `$$NAME` for one node or token, operators included (`$A $$OP $B`);
//! * `$_` for any one node, without remembering it; `\$NAME` is the text
//!   `$NAME` itself.
//!
//! White space, line breaks, comments and optional tokens (a trailing
//! comma, `async`) do not matter; everything else does.
//!
//! * [`Pattern::compile`] parses the pattern with the document's grammar;
//! * [`Pattern::find`] finds it in a text;
//! * [`Template`] and [`edits`] make the replacements.

mod pattern;
mod rewrite;
mod search;

pub use pattern::Pattern;
pub use rewrite::{edits, Edit, Template};
pub use search::{Capture, Found, Match};
pub use tree_sitter::Parser;

/// What a metavariable stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arity {
    /// `$A`: one named node.
    One,
    /// `$$A`: one node or token.
    Any,
    /// `$$$A`: any number of nodes.
    Many,
}

/// A part of a pattern or a replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    Text(String),
    /// The metavariable, by its name (empty for `$$$`).
    Var(Arity, String),
}

/// Cuts a pattern or replacement at its metavariables: `$`, `$$` or `$$$`
/// and a name of capitals, digits and `_` that does not start with a digit.
pub(crate) fn pieces(text: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        let dollars = rest[at..].bytes().take_while(|b| *b == b'$').count();
        let after = &rest[at + dollars..];
        let len = after
            .bytes()
            .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
            .count();
        let name = &after[..len];
        // `$FOOd` and `$Foo` are names of the language (PHP, shells)
        let whole = !after[len..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric())
            && !name.starts_with(|c: char| c.is_ascii_digit());
        let arity = match dollars {
            1 if whole && !name.is_empty() => Some(Arity::One),
            2 if whole && !name.is_empty() => Some(Arity::Any),
            3 if whole => Some(Arity::Many),
            _ => None,
        };
        let end = at + dollars + len;
        match arity {
            Some(_) if rest[..at].ends_with('\\') => {
                plain.push_str(&rest[..at - 1]);
                plain.push_str(&rest[at..end]);
            }
            Some(arity) => {
                plain.push_str(&rest[..at]);
                if !plain.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut plain)));
                }
                out.push(Piece::Var(arity, name.to_string()));
            }
            None => plain.push_str(&rest[..end]),
        }
        rest = &rest[end..];
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        out.push(Piece::Text(plain));
    }
    out
}

/// Whether a metavariable of this name is remembered (`$_` and `$_X` are
/// not, nor is a bare `$$$`).
pub(crate) fn remembered(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('_')
}

#[cfg(test)]
mod tests;
