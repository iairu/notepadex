//! Math: LaTeX as the Markdown Preview reads it (RaTeX), MathML (HTML and
//! EPUB) and Office Math (Word's own, editable equations), through one small
//! tree of formulas.

use crate::dom::El;
use crate::{attr_esc, esc};
use ratex_font::symbols::{get_symbol, get_symbol_by_codepoint, Group, Mode};
use ratex_parser::parse_node::{AlignType, AtomFamily, ParseNode, ProofBranch, StyleStr};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Var {
    /// Letters italic, the rest upright.
    Normal,
    Roman,
    Bold,
    BoldItalic,
    Double,
    Script,
    Fraktur,
    Sans,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ord,
    Num,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    /// ∑, ∫ and the like.
    Big,
}

#[derive(Debug, Clone, PartialEq)]
pub enum M {
    Row(Vec<M>),
    Sym {
        text: String,
        kind: Kind,
        var: Var,
    },
    /// An upright function name: sin, lim.
    Name(String),
    Text(String, Var),
    /// A space, in em.
    Space(f64),
    Frac {
        num: Box<M>,
        den: Box<M>,
        bar: bool,
    },
    Root {
        body: Box<M>,
        index: Option<Box<M>>,
    },
    Scripts {
        base: Box<M>,
        sub: Option<Box<M>>,
        sup: Option<Box<M>>,
        /// Under and over the base rather than beside it.
        limits: bool,
    },
    /// A mark over (or under) the base: a hat, a bar, a brace.
    Accent {
        base: Box<M>,
        mark: char,
        under: bool,
        stretchy: bool,
    },
    Fence {
        open: String,
        close: String,
        body: Box<M>,
    },
    Table {
        rows: Vec<Vec<M>>,
        align: Vec<char>,
    },
    Boxed(Box<M>),
    Cancel(Box<M>),
    Phantom(Box<M>),
}

impl M {
    fn empty() -> M {
        M::Row(Vec::new())
    }

    fn row(mut v: Vec<M>) -> M {
        if v.len() == 1 {
            v.pop().unwrap()
        } else {
            M::Row(v)
        }
    }

    fn sym(text: impl Into<String>, kind: Kind) -> M {
        M::Sym {
            text: text.into(),
            kind,
            var: Var::Normal,
        }
    }

    fn is_empty(&self) -> bool {
        matches!(self, M::Row(v) if v.iter().all(M::is_empty))
    }

    fn kind(&self) -> Option<Kind> {
        match self {
            M::Sym { kind, .. } => Some(*kind),
            _ => None,
        }
    }
}

// ----- Letters ---------------------------------------------------------------

/// `c` as a mathematical alphanumeric symbol: 𝐀, ℝ, 𝔤.
fn styled(c: char, var: Var) -> char {
    let exception = match (var, c) {
        (Var::Double, 'C') => 'ℂ',
        (Var::Double, 'H') => 'ℍ',
        (Var::Double, 'N') => 'ℕ',
        (Var::Double, 'P') => 'ℙ',
        (Var::Double, 'Q') => 'ℚ',
        (Var::Double, 'R') => 'ℝ',
        (Var::Double, 'Z') => 'ℤ',
        (Var::Script, 'B') => 'ℬ',
        (Var::Script, 'E') => 'ℰ',
        (Var::Script, 'F') => 'ℱ',
        (Var::Script, 'H') => 'ℋ',
        (Var::Script, 'I') => 'ℐ',
        (Var::Script, 'L') => 'ℒ',
        (Var::Script, 'M') => 'ℳ',
        (Var::Script, 'R') => 'ℛ',
        (Var::Script, 'e') => 'ℯ',
        (Var::Script, 'g') => 'ℊ',
        (Var::Script, 'o') => 'ℴ',
        (Var::Fraktur, 'C') => 'ℭ',
        (Var::Fraktur, 'H') => 'ℌ',
        (Var::Fraktur, 'I') => 'ℑ',
        (Var::Fraktur, 'R') => 'ℜ',
        (Var::Fraktur, 'Z') => 'ℨ',
        _ => '\0',
    };
    if exception != '\0' {
        return exception;
    }
    let letters = match var {
        Var::Normal | Var::Roman => return c,
        Var::Bold => 0x1D400,
        Var::BoldItalic => 0x1D468,
        Var::Script => 0x1D49C,
        Var::Fraktur => 0x1D504,
        Var::Double => 0x1D538,
        Var::Sans => 0x1D5A0,
        Var::Mono => 0x1D670,
    };
    let digits = match var {
        Var::Bold => 0x1D7CE,
        Var::Double => 0x1D7D8,
        Var::Sans => 0x1D7E2,
        Var::Mono => 0x1D7F6,
        _ => 0,
    };
    let greek = match var {
        Var::Bold => 0x1D6A8,
        Var::BoldItalic => 0x1D71C,
        _ => 0,
    };
    let code = match c {
        'A'..='Z' => letters + (c as u32 - 'A' as u32),
        'a'..='z' => letters + 26 + (c as u32 - 'a' as u32),
        '0'..='9' if digits != 0 => digits + (c as u32 - '0' as u32),
        'Α'..='Ω' if greek != 0 => greek + (c as u32 - 'Α' as u32),
        'α'..='ω' if greek != 0 => greek + 26 + (c as u32 - 'α' as u32),
        _ => return c,
    };
    char::from_u32(code).unwrap_or(c)
}

/// The letter and the style of a mathematical alphanumeric symbol.
fn unstyled(c: char) -> Option<(char, Var)> {
    static MAP: OnceLock<HashMap<char, (char, Var)>> = OnceLock::new();
    let map = MAP.get_or_init(|| {
        let mut m = HashMap::new();
        let all = ('A'..='Z')
            .chain('a'..='z')
            .chain('0'..='9')
            .chain('Α'..='Ω')
            .chain('α'..='ω');
        for c in all {
            for var in [
                Var::Bold,
                Var::BoldItalic,
                Var::Script,
                Var::Fraktur,
                Var::Double,
                Var::Sans,
                Var::Mono,
            ] {
                let s = styled(c, var);
                if s != c {
                    m.entry(s).or_insert((c, var));
                }
            }
        }
        // italic letters are what a letter is in math anyway
        for (i, c) in ('A'..='Z').chain('a'..='z').enumerate() {
            m.extend(char::from_u32(0x1D434 + i as u32).map(|s| (s, (c, Var::Normal))));
        }
        for (i, c) in ('Α'..='Ω').chain('α'..='ω').enumerate() {
            // the capitals' block has the theta symbol after the omega
            let i = if i >= 25 { i + 1 } else { i } as u32;
            m.extend(char::from_u32(0x1D6E2 + i).map(|s| (s, (c, Var::Normal))));
        }
        m.insert('ℎ', ('h', Var::Normal));
        m
    });
    map.get(&c).copied()
}

fn styled_text(text: &str, var: Var) -> String {
    text.chars().map(|c| styled(c, var)).collect()
}

// ----- LaTeX in --------------------------------------------------------------

/// Reads LaTeX.
pub fn from_tex(tex: &str, display: bool) -> Result<M, String> {
    let nodes = ratex_parser::parse(tex).map_err(|e| e.to_string())?;
    let cx = Tex { display };
    Ok(cx.row(&nodes, Var::Normal))
}

struct Tex {
    display: bool,
}

fn char_of(name: &str, mode: Mode) -> String {
    if let Some(c) = get_symbol(name, mode).and_then(|s| s.codepoint) {
        return c.to_string();
    }
    if !name.starts_with('\\') {
        return name.to_string();
    }
    match name {
        "\\@not" => "\u{338}".into(),
        "\\iiint" => "∭".into(),
        "\\iint" => "∬".into(),
        "\\oiint" => "∯".into(),
        "\\oiiint" => "∰".into(),
        _ => name.trim_start_matches('\\').to_string(),
    }
}

fn delim(d: &str) -> String {
    match d {
        "." | "" => String::new(),
        "<" | "\\lt" | "\\langle" => "⟨".into(),
        ">" | "\\gt" | "\\rangle" => "⟩".into(),
        "\\{" | "\\lbrace" => "{".into(),
        "\\}" | "\\rbrace" => "}".into(),
        "|" | "\\vert" | "\\lvert" | "\\rvert" => "|".into(),
        "\\|" | "\\Vert" | "\\lVert" | "\\rVert" => "‖".into(),
        d => char_of(d, Mode::Math),
    }
}

fn accent_mark(label: &str) -> Option<(char, bool)> {
    Some(match label {
        "\\hat" | "\\^" => ('^', false),
        "\\widehat" | "\\widecheck" if label == "\\widehat" => ('^', true),
        "\\widecheck" => ('ˇ', true),
        "\\check" | "\\v" => ('ˇ', false),
        "\\tilde" | "\\~" => ('~', false),
        "\\widetilde" | "\\utilde" => ('~', true),
        "\\acute" | "\\'" => ('´', false),
        "\\grave" | "\\`" => ('`', false),
        "\\dot" | "\\." => ('˙', false),
        "\\ddot" | "\\\"" => ('¨', false),
        "\\bar" | "\\=" => ('¯', false),
        "\\breve" | "\\u" => ('˘', false),
        "\\mathring" | "\\r" => ('˚', false),
        "\\vec" => ('→', false),
        "\\overrightarrow" | "\\underrightarrow" | "\\Overrightarrow" => ('→', true),
        "\\overleftarrow" | "\\underleftarrow" => ('←', true),
        "\\overleftrightarrow" | "\\underleftrightarrow" => ('↔', true),
        "\\overgroup" | "\\undergroup" | "\\overparen" => ('⏜', true),
        _ => return None,
    })
}

fn em(m: &ratex_parser::parse_node::Measurement) -> f64 {
    m.number
        * match m.unit.as_str() {
            "mu" => 1.0 / 18.0,
            "ex" => 0.43,
            "pt" | "bp" => 0.1,
            "cm" => 2.85,
            "mm" => 0.285,
            "in" => 7.2,
            "px" => 0.075,
            _ => 1.0,
        }
}

fn font_var(font: &str) -> Var {
    match font.trim_start_matches('\\') {
        "mathrm" | "rm" | "textrm" | "textup" | "mathnormal" | "textnormal" | "text" => Var::Roman,
        "mathbf" | "bf" | "bold" | "textbf" => Var::Bold,
        "boldsymbol" | "bm" => Var::BoldItalic,
        "mathbb" | "Bbb" => Var::Double,
        "mathcal" | "cal" | "mathscr" => Var::Script,
        "mathfrak" | "frak" => Var::Fraktur,
        "mathsf" | "sf" | "textsf" => Var::Sans,
        "mathtt" | "tt" | "texttt" => Var::Mono,
        _ => Var::Normal,
    }
}

impl Tex {
    fn row(&self, nodes: &[ParseNode], var: Var) -> M {
        let mut out = Vec::new();
        for n in nodes {
            self.push(&mut out, n, var);
        }
        M::row(out)
    }

    fn one(&self, node: &ParseNode, var: Var) -> M {
        self.row(std::slice::from_ref(node), var)
    }

    fn boxed(&self, node: &ParseNode, var: Var) -> Box<M> {
        Box::new(self.one(node, var))
    }

    fn sym(&self, out: &mut Vec<M>, name: &str, kind: Kind, var: Var) {
        let text = char_of(name, Mode::Math);
        // ≠: the relation with a slash through it
        if let (Some(M::Sym { text: last, .. }), Kind::Rel) = (out.last(), kind) {
            if last == "\u{338}" {
                let joined = negated(&text);
                out.pop();
                out.push(M::sym(joined, Kind::Rel));
                return;
            }
        }
        if kind == Kind::Ord && (text == "." || text.chars().all(|c| c.is_ascii_digit())) {
            if let Some(M::Sym {
                text: last,
                kind: Kind::Num,
                var: v,
            }) = out.last_mut()
            {
                if *v == var {
                    last.push_str(&text);
                    return;
                }
            }
            out.push(M::Sym {
                text,
                kind: Kind::Num,
                var,
            });
            return;
        }
        out.push(M::Sym { text, kind, var });
    }

    /// The plain text of `\text{...}` and `\operatorname{...}`.
    fn plain(&self, nodes: &[ParseNode]) -> Option<String> {
        let mut s = String::new();
        for n in nodes {
            match n {
                ParseNode::TextOrd { text, mode, .. }
                | ParseNode::MathOrd { text, mode, .. }
                | ParseNode::Atom { text, mode, .. } => {
                    let mode = match mode {
                        ratex_parser::parse_node::Mode::Math => Mode::Math,
                        ratex_parser::parse_node::Mode::Text => Mode::Text,
                    };
                    s.push_str(&char_of(text, mode));
                }
                ParseNode::SpacingNode { .. } => s.push(' '),
                ParseNode::Kern { dimension, .. } => {
                    if em(dimension) > 0.1 {
                        s.push(' ');
                    }
                }
                ParseNode::OrdGroup { body, .. }
                | ParseNode::Styling { body, .. }
                | ParseNode::Text { body, .. } => s.push_str(&self.plain(body)?),
                ParseNode::Font { body, .. } => {
                    s.push_str(&self.plain(std::slice::from_ref(body))?)
                }
                _ => return None,
            }
        }
        Some(s)
    }

    fn proof(&self, b: &ProofBranch) -> M {
        let conclusion = self.row(&b.conclusion, Var::Normal);
        if b.premises.is_empty() {
            return conclusion;
        }
        let mut num = Vec::new();
        for (i, p) in b.premises.iter().enumerate() {
            if i > 0 {
                num.push(M::Space(2.0));
            }
            num.push(self.proof(p));
        }
        M::Frac {
            num: Box::new(M::row(num)),
            den: Box::new(conclusion),
            bar: true,
        }
    }

    fn push(&self, out: &mut Vec<M>, node: &ParseNode, var: Var) {
        use ParseNode as P;
        match node {
            P::Atom { family, text, .. } => {
                let kind = match family {
                    AtomFamily::Bin => Kind::Bin,
                    AtomFamily::Rel => Kind::Rel,
                    AtomFamily::Open => Kind::Open,
                    AtomFamily::Close => Kind::Close,
                    AtomFamily::Punct => Kind::Punct,
                    AtomFamily::Inner => Kind::Ord,
                };
                self.sym(out, text, kind, Var::Normal)
            }
            P::MathOrd { text, .. } | P::TextOrd { text, .. } | P::OpToken { text, .. } => {
                self.sym(out, text, Kind::Ord, var)
            }
            P::SpacingNode { text, .. } => {
                if matches!(
                    text.as_str(),
                    "\\ " | " " | "~" | "\\space" | "\\nobreakspace"
                ) {
                    out.push(M::Space(0.25));
                }
            }
            P::Kern { dimension, .. } => out.push(M::Space(em(dimension))),
            P::OrdGroup { body, .. } => {
                // a group is one item: {a+b} is spaced as one, and a base
                let m = self.row(body, var);
                if !m.is_empty() {
                    out.push(m);
                }
            }
            P::Styling { style, body, .. } => {
                let inner = Tex {
                    display: *style == StyleStr::Display,
                };
                out.push(inner.row(body, var));
            }
            P::Sizing { body, .. }
            | P::Color { body, .. }
            | P::Href { body, .. }
            | P::Html { body, .. }
            | P::HBox { body, .. } => {
                for n in body {
                    self.push(out, n, var);
                }
            }
            P::Pmb { body, .. } => out.push(self.row(body, Var::BoldItalic)),
            P::SupSub { base, sup, sub, .. } => {
                let limits = match base.as_deref() {
                    Some(P::Op { limits, .. }) => *limits && self.display,
                    Some(P::OperatorName {
                        always_handle_sup_sub,
                        limits,
                        ..
                    }) => (*always_handle_sup_sub || *limits) && self.display,
                    Some(P::HorizBrace { .. }) => true,
                    _ => false,
                };
                let script = Tex { display: false };
                let base = match base {
                    Some(b) => self.boxed(b, var),
                    None => Box::new(M::empty()),
                };
                out.push(M::Scripts {
                    base,
                    sub: sub.as_ref().map(|n| script.boxed(n, var)),
                    sup: sup.as_ref().map(|n| script.boxed(n, var)),
                    limits,
                });
            }
            P::GenFrac {
                numer,
                denom,
                has_bar_line,
                left_delim,
                right_delim,
                ..
            } => {
                let inner = Tex { display: false };
                let frac = M::Frac {
                    num: inner.boxed(numer, var),
                    den: inner.boxed(denom, var),
                    bar: *has_bar_line,
                };
                let open = delim(left_delim.as_deref().unwrap_or(""));
                let close = delim(right_delim.as_deref().unwrap_or(""));
                if open.is_empty() && close.is_empty() {
                    out.push(frac);
                } else {
                    out.push(M::Fence {
                        open,
                        close,
                        body: Box::new(frac),
                    });
                }
            }
            P::Sqrt { body, index, .. } => out.push(M::Root {
                body: self.boxed(body, var),
                index: index.as_ref().map(|i| self.boxed(i, var)),
            }),
            P::Accent { label, base, .. } | P::AccentUnder { label, base, .. } => {
                let base = self.boxed(base, var);
                match accent_mark(label) {
                    Some((mark, stretchy)) => out.push(M::Accent {
                        base,
                        mark,
                        under: matches!(node, P::AccentUnder { .. }),
                        stretchy,
                    }),
                    None => out.push(*base),
                }
            }
            P::Overline { body, .. } => out.push(M::Accent {
                base: self.boxed(body, var),
                mark: '¯',
                under: false,
                stretchy: true,
            }),
            P::Underline { body, .. } => out.push(M::Accent {
                base: self.boxed(body, var),
                mark: '_',
                under: true,
                stretchy: true,
            }),
            P::HorizBrace {
                label,
                is_over,
                base,
                ..
            } => out.push(M::Accent {
                base: self.boxed(base, var),
                mark: match (label.contains("bracket"), is_over) {
                    (true, true) => '⎴',
                    (true, false) => '⎵',
                    (false, true) => '⏞',
                    (false, false) => '⏟',
                },
                under: !is_over,
                stretchy: true,
            }),
            P::Op {
                symbol, name, body, ..
            } => match (name, body) {
                (Some(name), _) if *symbol => {
                    out.push(M::sym(char_of(name, Mode::Math), Kind::Big))
                }
                (Some(name), _) => out.push(M::Name(
                    match name.trim_start_matches('\\') {
                        "limsup" => "lim sup",
                        "liminf" => "lim inf",
                        n => n,
                    }
                    .to_string(),
                )),
                (None, Some(body)) => out.push(self.row(body, var)),
                (None, None) => {}
            },
            P::OperatorName { body, .. } => out.push(match self.plain(body) {
                Some(name) => M::Name(name),
                None => self.row(body, Var::Roman),
            }),
            P::Font { font, body, .. } => {
                let v = font_var(font);
                match (v, self.plain(std::slice::from_ref(body))) {
                    // \mathrm{Var}: a name, not letters one by one
                    (Var::Roman, Some(t))
                        if t.chars().count() > 1 && t.chars().all(char::is_alphabetic) =>
                    {
                        out.push(M::Text(t, Var::Roman))
                    }
                    _ => out.push(self.one(body, v)),
                }
            }
            P::Text { body, font, .. } => {
                let v = font.as_deref().map_or(Var::Roman, font_var);
                match self.plain(body) {
                    Some(t) => out.push(M::Text(t, v)),
                    None => out.push(self.row(body, v)),
                }
            }
            P::DelimSizing {
                mclass, delim: d, ..
            } => out.push(M::sym(
                delim(d),
                match mclass.as_str() {
                    "mopen" => Kind::Open,
                    "mclose" => Kind::Close,
                    "mrel" => Kind::Rel,
                    _ => Kind::Ord,
                },
            )),
            P::LeftRight {
                body, left, right, ..
            } => out.push(M::Fence {
                open: delim(left),
                close: delim(right),
                body: Box::new(self.row(body, var)),
            }),
            P::Middle { delim: d, .. } => out.push(M::sym(delim(d), Kind::Rel)),
            P::Phantom { body, .. } => out.push(M::Phantom(Box::new(self.row(body, var)))),
            P::Smash { body, .. } | P::RaiseBox { body, .. } | P::VCenter { body, .. } => {
                self.push(out, body, var)
            }
            P::Lap { body, .. } => self.push(out, body, var),
            P::MClass { mclass, body, .. } => {
                let inner = self.row(body, var);
                match inner {
                    M::Sym { text, var, .. } => {
                        let kind = match mclass.as_str() {
                            "mbin" => Kind::Bin,
                            "mrel" => Kind::Rel,
                            "mopen" => Kind::Open,
                            "mclose" => Kind::Close,
                            "mpunct" => Kind::Punct,
                            _ => Kind::Ord,
                        };
                        out.push(M::Sym { text, kind, var })
                    }
                    m => out.push(m),
                }
            }
            P::Array { body, cols, .. } => {
                let align: Vec<char> = cols
                    .iter()
                    .flatten()
                    .filter(|c| matches!(c.align_type, AlignType::Align))
                    .map(|c| {
                        c.align
                            .as_deref()
                            .and_then(|a| a.chars().next())
                            .unwrap_or('c')
                    })
                    .collect();
                out.push(M::Table {
                    rows: body
                        .iter()
                        .map(|r| r.iter().map(|c| self.one(c, var)).collect())
                        .collect(),
                    align,
                })
            }
            P::Verb { body, .. } => out.push(M::Text(body.clone(), Var::Mono)),
            P::Enclose { label, body, .. } => {
                let inner = self.boxed(body, var);
                match label.as_str() {
                    "\\cancel" | "\\bcancel" | "\\xcancel" | "\\sout" => out.push(M::Cancel(inner)),
                    "\\fbox" | "\\boxed" | "\\fcolorbox" => out.push(M::Boxed(inner)),
                    _ => out.push(*inner),
                }
            }
            P::MathChoice { display, text, .. } => {
                for n in if self.display { display } else { text } {
                    self.push(out, n, var);
                }
            }
            P::XArrow {
                label, body, below, ..
            } => {
                let arrow = match label.trim_start_matches("\\x") {
                    "leftarrow" => "←",
                    "leftrightarrow" => "↔",
                    "Rightarrow" => "⇒",
                    "Leftarrow" => "⇐",
                    "Leftrightarrow" => "⇔",
                    "mapsto" => "↦",
                    "hookrightarrow" => "↪",
                    "hookleftarrow" => "↩",
                    "longequal" => "=",
                    "rightleftharpoons" | "rightleftarrows" => "⇌",
                    _ => "→",
                };
                let script = Tex { display: false };
                let over = script.boxed(body, var);
                out.push(M::Scripts {
                    base: Box::new(M::sym(arrow, Kind::Rel)),
                    sub: below.as_ref().map(|b| script.boxed(b, var)),
                    sup: (!over.is_empty()).then_some(over),
                    limits: true,
                });
            }
            P::Tag { body, tag, .. } => {
                for n in body {
                    self.push(out, n, var);
                }
                out.push(M::Space(2.0));
                out.push(match self.plain(tag) {
                    Some(t) => M::Text(t, Var::Roman),
                    None => self.row(tag, Var::Roman),
                });
            }
            P::HtmlMathMl { mathml, .. } => {
                for n in mathml {
                    match n {
                        P::TextOrd { text, .. } if text == "\u{338}" => {
                            out.push(M::sym(text.as_str(), Kind::Rel))
                        }
                        n => self.push(out, n, var),
                    }
                }
            }
            P::CdLabel { label, .. } => self.push(out, label, var),
            P::CdLabelParent { fragment, .. } => self.push(out, fragment, var),
            P::CdArrow {
                direction,
                label_above,
                label_below,
                ..
            } => {
                let arrow = match direction.as_str() {
                    "right" => "→",
                    "left" => "←",
                    "up" => "↑",
                    "down" => "↓",
                    "horiz_eq" => "=",
                    "vert_eq" => "‖",
                    _ => return,
                };
                let limits = matches!(direction.as_str(), "right" | "left");
                out.push(M::Scripts {
                    base: Box::new(M::sym(arrow, Kind::Rel)),
                    sub: label_below.as_ref().map(|l| self.boxed(l, var)),
                    sup: label_above.as_ref().map(|l| self.boxed(l, var)),
                    limits,
                });
            }
            P::ProofTree { tree, .. } => out.push(self.proof(tree)),
            P::IncludeGraphics { alt, .. } => out.push(M::Text(alt.clone(), Var::Roman)),
            P::VPhantom { .. }
            | P::AccentToken { .. }
            | P::ColorToken { .. }
            | P::Size { .. }
            | P::LeftRightRight { .. }
            | P::Rule { .. }
            | P::Environment { .. }
            | P::Cr { .. }
            | P::Infix { .. }
            | P::Internal { .. }
            | P::Url { .. }
            | P::Raw { .. }
            | P::NoNumber { .. } => {}
        }
    }
}

const NEGATED: &[(char, char)] = &[
    ('=', '≠'),
    ('∈', '∉'),
    ('∋', '∌'),
    ('<', '≮'),
    ('>', '≯'),
    ('≤', '≰'),
    ('≥', '≱'),
    ('⊂', '⊄'),
    ('⊃', '⊅'),
    ('⊆', '⊈'),
    ('⊇', '⊉'),
    ('∼', '≁'),
    ('≡', '≢'),
    ('≅', '≇'),
    ('≈', '≉'),
    ('∣', '∤'),
    ('∥', '∦'),
    ('∃', '∄'),
];

fn negated(text: &str) -> String {
    let c = text.chars().next().unwrap_or(' ');
    match NEGATED.iter().find(|(p, _)| *p == c) {
        Some((_, n)) => n.to_string(),
        None => format!("{text}\u{338}"),
    }
}

// ----- MathML out ------------------------------------------------------------

/// The formula as a MathML `<math>` element, with the LaTeX beside it for
/// the programs that read it back.
pub fn to_mathml(m: &M, tex: &str, display: bool) -> String {
    let mut s = String::from("<math xmlns=\"http://www.w3.org/1998/Math/MathML\"");
    if display {
        s.push_str(" display=\"block\"");
    }
    s.push_str("><semantics><mrow>");
    ml(m, &mut s);
    s.push_str("</mrow><annotation encoding=\"application/x-tex\">");
    s.push_str(&esc(tex));
    s.push_str("</annotation></semantics></math>");
    s
}

fn ml_row(m: &M, s: &mut String) {
    if matches!(m, M::Row(_)) {
        s.push_str("<mrow>");
        ml(m, s);
        s.push_str("</mrow>");
    } else {
        ml(m, s);
    }
}

fn ml(m: &M, s: &mut String) {
    match m {
        M::Row(v) => {
            for m in v {
                ml_row(m, s);
            }
        }
        M::Sym { text, kind, var } => {
            let t = esc(&styled_text(text, *var));
            match kind {
                Kind::Num => s.push_str(&format!("<mn>{t}</mn>")),
                Kind::Ord => {
                    let letters = text.chars().all(char::is_alphabetic);
                    if letters && *var == Var::Roman {
                        s.push_str(&format!("<mi mathvariant=\"normal\">{t}</mi>"));
                    } else if letters || text == "∞" || text == "∅" {
                        s.push_str(&format!("<mi>{t}</mi>"));
                    } else {
                        s.push_str(&format!("<mo stretchy=\"false\">{t}</mo>"));
                    }
                }
                Kind::Open | Kind::Close => {
                    let form = if *kind == Kind::Open {
                        "prefix"
                    } else {
                        "postfix"
                    };
                    s.push_str(&format!("<mo form=\"{form}\" stretchy=\"false\">{t}</mo>"))
                }
                Kind::Bin | Kind::Rel | Kind::Punct | Kind::Big => {
                    s.push_str(&format!("<mo>{t}</mo>"))
                }
            }
        }
        M::Name(n) => s.push_str(&format!("<mi>{}</mi><mo>\u{2061}</mo>", esc(n))),
        M::Text(t, var) => {
            let t = styled_text(t, *var).replace(' ', "\u{a0}");
            s.push_str(&format!("<mtext>{}</mtext>", esc(&t)))
        }
        M::Space(w) => s.push_str(&format!("<mspace width=\"{:.3}em\"/>", w)),
        M::Frac { num, den, bar } => {
            s.push_str(if *bar {
                "<mfrac>"
            } else {
                "<mfrac linethickness=\"0\">"
            });
            ml_row(num, s);
            ml_row(den, s);
            s.push_str("</mfrac>");
        }
        M::Root { body, index } => match index {
            None => {
                s.push_str("<msqrt>");
                ml_row(body, s);
                s.push_str("</msqrt>");
            }
            Some(i) => {
                s.push_str("<mroot>");
                ml_row(body, s);
                ml_row(i, s);
                s.push_str("</mroot>");
            }
        },
        M::Scripts {
            base,
            sub,
            sup,
            limits,
        } => {
            let tag = match (limits, sub.is_some(), sup.is_some()) {
                (_, false, false) => return ml_row(base, s),
                (false, true, true) => "msubsup",
                (false, true, false) => "msub",
                (false, false, true) => "msup",
                (true, true, true) => "munderover",
                (true, true, false) => "munder",
                (true, false, true) => "mover",
            };
            s.push_str(&format!("<{tag}>"));
            match &**base {
                // no function application inside the base
                M::Name(n) => s.push_str(&format!("<mi>{}</mi>", esc(n))),
                b => ml_row(b, s),
            }
            for m in [sub, sup].into_iter().flatten() {
                ml_row(m, s);
            }
            s.push_str(&format!("</{tag}>"));
            if matches!(**base, M::Name(_)) {
                s.push_str("<mo>\u{2061}</mo>");
            }
        }
        M::Accent {
            base,
            mark,
            under,
            stretchy,
        } => {
            let (tag, at) = if *under {
                ("munder", "accentunder")
            } else {
                ("mover", "accent")
            };
            s.push_str(&format!("<{tag} {at}=\"true\">"));
            ml_row(base, s);
            s.push_str(&format!("<mo stretchy=\"{stretchy}\">{mark}</mo></{tag}>"));
        }
        M::Fence { open, close, body } => {
            s.push_str("<mrow>");
            for (d, form) in [(open, "prefix"), (close, "postfix")] {
                if form == "postfix" {
                    ml_row(body, s);
                }
                if !d.is_empty() {
                    s.push_str(&format!(
                        "<mo form=\"{form}\" fence=\"true\" stretchy=\"true\">{}</mo>",
                        esc(d)
                    ));
                }
            }
            s.push_str("</mrow>");
        }
        M::Table { rows, align } => {
            s.push_str("<mtable>");
            for row in rows {
                s.push_str("<mtr>");
                for (i, c) in row.iter().enumerate() {
                    let a = match align.get(i) {
                        Some('l') => "left",
                        Some('r') => "right",
                        _ => "center",
                    };
                    s.push_str(&format!(
                        "<mtd columnalign=\"{a}\" style=\"text-align: {a}\">"
                    ));
                    ml_row(c, s);
                    s.push_str("</mtd>");
                }
                s.push_str("</mtr>");
            }
            s.push_str("</mtable>");
        }
        M::Boxed(b) => {
            s.push_str("<mrow class=\"boxed\" style=\"border: 1px solid; padding: 0.2em\">");
            ml(b, s);
            s.push_str("</mrow>");
        }
        M::Cancel(b) => {
            s.push_str("<mrow class=\"cancel\" style=\"background: linear-gradient(to top right, transparent 48%, currentColor 49%, currentColor 51%, transparent 52%)\">");
            ml(b, s);
            s.push_str("</mrow>");
        }
        M::Phantom(b) => {
            s.push_str("<mphantom>");
            ml_row(b, s);
            s.push_str("</mphantom>");
        }
    }
}

// ----- Office Math out -------------------------------------------------------

/// The formula as `<m:oMath>` (inline).
pub fn to_omml(m: &M) -> String {
    let mut s = String::from("<m:oMath>");
    om(m, &mut s);
    s.push_str("</m:oMath>");
    s
}

fn om_run(text: &str, props: &str, s: &mut String) {
    s.push_str(&format!(
        "<m:r>{}<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/></w:rPr><m:t xml:space=\"preserve\">{}</m:t></m:r>",
        if props.is_empty() {
            String::new()
        } else {
            format!("<m:rPr>{props}</m:rPr>")
        },
        esc(text)
    ));
}

fn var_props(var: Var) -> &'static str {
    match var {
        Var::Normal => "",
        Var::Roman => "<m:sty m:val=\"p\"/>",
        Var::Bold => "<m:sty m:val=\"b\"/>",
        Var::BoldItalic => "<m:sty m:val=\"bi\"/>",
        Var::Double => "<m:scr m:val=\"double-struck\"/><m:sty m:val=\"p\"/>",
        Var::Script => "<m:scr m:val=\"script\"/><m:sty m:val=\"p\"/>",
        Var::Fraktur => "<m:scr m:val=\"fraktur\"/><m:sty m:val=\"p\"/>",
        Var::Sans => "<m:scr m:val=\"sans-serif\"/><m:sty m:val=\"p\"/>",
        Var::Mono => "<m:scr m:val=\"monospace\"/><m:sty m:val=\"p\"/>",
    }
}

/// `<m:tag>` with `m` in it.
fn om_in(tag: &str, m: &M, s: &mut String) {
    s.push_str(&format!("<m:{tag}>"));
    om(m, s);
    s.push_str(&format!("</m:{tag}>"));
}

/// How many of `rest` an operator before them applies to.
fn operand_len(rest: &[M], sum: bool) -> usize {
    let mut depth = 0i32;
    let mut n = 0;
    for (i, m) in rest.iter().enumerate() {
        match m.kind() {
            Some(Kind::Open) => depth += 1,
            Some(Kind::Close) if depth == 0 => break,
            Some(Kind::Close) => {
                depth -= 1;
                n = i + 1;
                if depth == 0 && !sum {
                    break;
                }
                continue;
            }
            Some(Kind::Rel | Kind::Punct) if depth == 0 => break,
            Some(Kind::Bin) if depth == 0 && i > 0 => break,
            _ => {}
        }
        n = i + 1;
        // sin x: the next item; a sum: up to the next sign
        if depth == 0 && !sum && !matches!(m, M::Space(_)) {
            break;
        }
    }
    n
}

fn om(m: &M, s: &mut String) {
    let row = match m {
        M::Row(v) => v.as_slice(),
        m => std::slice::from_ref(m),
    };
    let mut i = 0;
    while i < row.len() {
        let m = &row[i];
        i += 1;
        let (base, sub, sup, limits) = match m {
            M::Scripts {
                base,
                sub,
                sup,
                limits,
            } => (&**base, sub.as_deref(), sup.as_deref(), *limits),
            m => (m, None, None, false),
        };
        match base {
            M::Sym {
                text,
                kind: Kind::Big,
                ..
            } => {
                let hide = |o: Option<&M>| if o.is_none() { "1" } else { "0" };
                s.push_str(&format!(
                    "<m:nary><m:naryPr><m:chr m:val=\"{}\"/><m:limLoc m:val=\"{}\"/><m:subHide m:val=\"{}\"/><m:supHide m:val=\"{}\"/></m:naryPr>",
                    attr_esc(text),
                    if limits { "undOvr" } else { "subSup" },
                    hide(sub),
                    hide(sup)
                ));
                let empty = M::empty();
                om_in("sub", sub.unwrap_or(&empty), s);
                om_in("sup", sup.unwrap_or(&empty), s);
                let n = operand_len(&row[i..], true);
                om_operand(&row[i..i + n], s);
                i += n;
                s.push_str("</m:nary>");
            }
            M::Name(name) => {
                let n = operand_len(&row[i..], false);
                let mut f = String::new();
                om_run(name, "<m:sty m:val=\"p\"/>", &mut f);
                let f = om_scripts(&f, sub, sup, limits);
                if n == 0 {
                    s.push_str(&f);
                } else {
                    s.push_str(&format!("<m:func><m:fName>{f}</m:fName>"));
                    om_operand(&row[i..i + n], s);
                    s.push_str("</m:func>");
                }
                i += n;
            }
            base if sub.is_some() || sup.is_some() => {
                let mut b = String::new();
                om(base, &mut b);
                s.push_str(&om_scripts(&b, sub, sup, limits));
            }
            m => om_one(m, s),
        }
    }
}

fn om_operand(items: &[M], s: &mut String) {
    s.push_str("<m:e>");
    let items = match items {
        [M::Space(_), rest @ ..] => rest,
        items => items,
    };
    if items.is_empty() {
        // Word shows an empty operand as a dotted box
        om_run("\u{200b}", "", s);
    } else {
        om(&M::Row(items.to_vec()), s);
    }
    s.push_str("</m:e>");
}

fn om_scripts(base: &str, sub: Option<&M>, sup: Option<&M>, limits: bool) -> String {
    let mut s = String::new();
    if limits {
        let mut inner = base.to_string();
        for (m, tag) in [(sub, "limLow"), (sup, "limUpp")] {
            if let Some(m) = m {
                let mut o = format!("<m:{tag}><m:e>{inner}</m:e>");
                om_in("lim", m, &mut o);
                o.push_str(&format!("</m:{tag}>"));
                inner = o;
            }
        }
        return inner;
    }
    let tag = match (sub, sup) {
        (Some(_), Some(_)) => "sSubSup",
        (Some(_), None) => "sSub",
        (None, Some(_)) => "sSup",
        (None, None) => return base.to_string(),
    };
    s.push_str(&format!("<m:{tag}><m:e>{base}</m:e>"));
    if let Some(m) = sub {
        om_in("sub", m, &mut s);
    }
    if let Some(m) = sup {
        om_in("sup", m, &mut s);
    }
    s.push_str(&format!("</m:{tag}>"));
    s
}

fn om_one(m: &M, s: &mut String) {
    match m {
        M::Row(_) | M::Scripts { .. } | M::Name(_) => om(m, s),
        M::Sym { text, var, .. } => om_run(text, var_props(*var), s),
        M::Text(t, var) => match var {
            Var::Roman | Var::Normal => om_run(t, "<m:nor/>", s),
            v => om_run(t, var_props(*v), s),
        },
        M::Space(w) => {
            let mut w = *w;
            let mut t = String::new();
            while w > 0.9 {
                t.push('\u{2003}');
                w -= 1.0;
            }
            if w > 0.4 {
                t.push('\u{2002}');
            } else if w > 0.23 {
                t.push('\u{2005}');
            } else if w > 0.1 {
                t.push('\u{2009}');
            }
            if !t.is_empty() {
                om_run(&t, "", s);
            }
        }
        M::Frac { num, den, bar } => {
            s.push_str("<m:f>");
            if !bar {
                s.push_str("<m:fPr><m:type m:val=\"noBar\"/></m:fPr>");
            }
            om_in("num", num, s);
            om_in("den", den, s);
            s.push_str("</m:f>");
        }
        M::Root { body, index } => {
            s.push_str("<m:rad>");
            match index {
                None => s.push_str("<m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/>"),
                Some(i) => om_in("deg", i, s),
            }
            om_in("e", body, s);
            s.push_str("</m:rad>");
        }
        M::Accent {
            base,
            mark,
            under,
            stretchy,
        } => {
            let (tag, props) = match (mark, under, stretchy) {
                ('¯', _, true) => ("bar", "<m:pos m:val=\"top\"/>".to_string()),
                ('_', _, _) => ("bar", "<m:pos m:val=\"bot\"/>".to_string()),
                ('⏞' | '⏟' | '⎴' | '⎵' | '⏜', _, _) | (_, true, _) => (
                    "groupChr",
                    if *under {
                        format!("<m:chr m:val=\"{mark}\"/><m:pos m:val=\"bot\"/><m:vertJc m:val=\"top\"/>")
                    } else {
                        format!("<m:chr m:val=\"{mark}\"/><m:pos m:val=\"top\"/><m:vertJc m:val=\"bot\"/>")
                    },
                ),
                _ => {
                    let c = match mark {
                        '^' => '\u{302}',
                        'ˇ' => '\u{30c}',
                        '~' => '\u{303}',
                        '´' => '\u{301}',
                        '`' => '\u{300}',
                        '˙' => '\u{307}',
                        '¨' => '\u{308}',
                        '¯' => '\u{305}',
                        '˘' => '\u{306}',
                        '˚' => '\u{30a}',
                        '→' => '\u{20d7}',
                        '←' => '\u{20d6}',
                        '↔' => '\u{20e1}',
                        c => *c,
                    };
                    ("acc", format!("<m:chr m:val=\"{c}\"/>"))
                }
            };
            s.push_str(&format!("<m:{tag}><m:{tag}Pr>{props}</m:{tag}Pr>"));
            om_in("e", base, s);
            s.push_str(&format!("</m:{tag}>"));
        }
        M::Fence { open, close, body } => {
            s.push_str(&format!(
                "<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr>",
                attr_esc(open),
                attr_esc(close)
            ));
            om_in("e", body, s);
            s.push_str("</m:d>");
        }
        M::Table { rows, align } => {
            if is_aligned(align) {
                // equations lined up at their signs
                s.push_str("<m:eqArr>");
                for row in rows {
                    s.push_str("<m:e>");
                    for (i, c) in row.iter().enumerate() {
                        if i > 0 {
                            om_run("&", "", s);
                        }
                        om(c, s);
                    }
                    s.push_str("</m:e>");
                }
                s.push_str("</m:eqArr>");
                return;
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            s.push_str("<m:m><m:mPr><m:mcs>");
            for i in 0..cols {
                let a = match align.get(i) {
                    Some('l') => "left",
                    Some('r') => "right",
                    _ => "center",
                };
                s.push_str(&format!(
                    "<m:mc><m:mcPr><m:count m:val=\"1\"/><m:mcJc m:val=\"{a}\"/></m:mcPr></m:mc>"
                ));
            }
            s.push_str("</m:mcs></m:mPr>");
            let empty = M::empty();
            for row in rows {
                s.push_str("<m:mr>");
                for i in 0..cols {
                    om_in("e", row.get(i).unwrap_or(&empty), s);
                }
                s.push_str("</m:mr>");
            }
            s.push_str("</m:m>");
        }
        M::Boxed(b) => {
            s.push_str("<m:borderBox>");
            om_in("e", b, s);
            s.push_str("</m:borderBox>");
        }
        M::Cancel(b) => {
            s.push_str("<m:borderBox><m:borderBoxPr><m:hideTop m:val=\"1\"/><m:hideBot m:val=\"1\"/><m:hideLeft m:val=\"1\"/><m:hideRight m:val=\"1\"/><m:strikeBLTR m:val=\"1\"/></m:borderBoxPr>");
            om_in("e", b, s);
            s.push_str("</m:borderBox>");
        }
        M::Phantom(b) => {
            s.push_str("<m:phant><m:phantPr><m:show m:val=\"0\"/></m:phantPr>");
            om_in("e", b, s);
            s.push_str("</m:phant>");
        }
    }
}

/// The columns of `aligned`: right, left, right, left.
fn is_aligned(align: &[char]) -> bool {
    align.len() >= 2
        && align
            .iter()
            .enumerate()
            .all(|(i, a)| *a == if i % 2 == 0 { 'r' } else { 'l' })
}

// ----- MathML in -------------------------------------------------------------

/// The LaTeX of a MathML `<math>` element: its annotation when it has one.
pub fn tex_of_mathml(math: &El) -> String {
    let mut found = None;
    math.walk(&mut |e| {
        if e.name == "annotation"
            && e.attr("encoding")
                .is_some_and(|x| x.eq_ignore_ascii_case("application/x-tex"))
        {
            found = Some(e.text().trim().to_string());
        }
    });
    if let Some(tex) = found.filter(|t| !t.is_empty()) {
        return tex;
    }
    to_tex(&from_mathml(math))
}

fn kids(e: &El) -> Vec<M> {
    e.els().map(from_mathml).collect()
}

fn nth(v: &mut [M], i: usize) -> Box<M> {
    Box::new(
        v.get_mut(i)
            .map_or_else(M::empty, |m| std::mem::replace(m, M::empty())),
    )
}

fn from_mathml(e: &El) -> M {
    let text = || {
        e.text()
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    // (a table reads its cells itself: twice for each table in another would
    // never end)
    let mut k = match e.name.as_str() {
        "mtable" => Vec::new(),
        _ => kids(e),
    };
    match e.name.as_str() {
        "annotation" | "annotation-xml" | "maligngroup" | "malignmark" => M::empty(),
        "mi" => {
            let t = text();
            let var = match e.attr("mathvariant") {
                Some("normal") => Var::Roman,
                Some("bold") => Var::Bold,
                Some("bold-italic") => Var::BoldItalic,
                Some("double-struck") => Var::Double,
                Some("script") => Var::Script,
                Some("fraktur") => Var::Fraktur,
                Some("sans-serif") => Var::Sans,
                Some("monospace") => Var::Mono,
                _ => Var::Normal,
            };
            if t.chars().count() > 1 && t.is_ascii() {
                M::Name(t)
            } else {
                letters(&t, var)
            }
        }
        "mn" => letters_kind(&text(), Var::Normal, Kind::Num),
        "mo" => {
            let t = text();
            match t.as_str() {
                "\u{2061}" | "\u{2062}" | "\u{2063}" | "\u{2064}" | "" => M::empty(),
                t if t.is_ascii() && t.len() > 1 && t.chars().all(char::is_alphabetic) => {
                    M::Name(t.to_string())
                }
                t => symbol(t),
            }
        }
        "mtext" | "ms" => M::Text(e.text().replace('\u{a0}', " "), Var::Roman),
        "mspace" => M::Space(
            e.attr("width")
                .and_then(|w| w.strip_suffix("em"))
                .and_then(|w| w.trim().parse().ok())
                .unwrap_or(0.0),
        ),
        "mfrac" => M::Frac {
            num: nth(&mut k, 0),
            den: nth(&mut k, 1),
            bar: !e.attr("linethickness").is_some_and(|t| {
                t.trim_end_matches(|c: char| c.is_alphabetic() || c == '%')
                    .parse::<f64>()
                    == Ok(0.0)
            }),
        },
        "msqrt" => M::Root {
            body: Box::new(tidy(k)),
            index: None,
        },
        "mroot" => M::Root {
            body: nth(&mut k, 0),
            index: Some(nth(&mut k, 1)),
        },
        "msub" => scripts(nth(&mut k, 0), Some(nth(&mut k, 1)), None, false),
        "msup" => scripts(nth(&mut k, 0), None, Some(nth(&mut k, 1)), false),
        "msubsup" => {
            let (b, sub, sup) = (nth(&mut k, 0), nth(&mut k, 1), nth(&mut k, 2));
            scripts(b, Some(sub), Some(sup), false)
        }
        "munder" => under_over(nth(&mut k, 0), Some(nth(&mut k, 1)), None),
        "mover" => under_over(nth(&mut k, 0), None, Some(nth(&mut k, 1))),
        "munderover" => {
            let (b, sub, sup) = (nth(&mut k, 0), nth(&mut k, 1), nth(&mut k, 2));
            under_over(b, Some(sub), Some(sup))
        }
        "mtable" => {
            let rows: Vec<&El> = e
                .els()
                .filter(|r| r.name == "mtr" || r.name == "mlabeledtr")
                .collect();
            let side = |c: &El| match c.attr("columnalign") {
                Some("left") => 'l',
                Some("right") => 'r',
                _ => 'c',
            };
            M::Table {
                align: rows
                    .first()
                    .map(|r| r.els().map(side).collect())
                    .unwrap_or_default(),
                rows: rows
                    .iter()
                    .map(|r| {
                        r.els()
                            .filter(|c| c.name == "mtd")
                            .map(|c| tidy(kids(c)))
                            .collect()
                    })
                    .collect(),
            }
        }
        "mfenced" => {
            let seps = e.attr("separators").unwrap_or(",").trim().to_string();
            let mut body = Vec::new();
            for (i, m) in k.into_iter().enumerate() {
                if i > 0 {
                    body.extend(
                        seps.chars()
                            .nth(i - 1)
                            .or(seps.chars().last())
                            .map(|c| symbol(&c.to_string())),
                    );
                }
                body.push(m);
            }
            M::Fence {
                open: e.attr("open").unwrap_or("(").to_string(),
                close: e.attr("close").unwrap_or(")").to_string(),
                body: Box::new(tidy(body)),
            }
        }
        "menclose" => {
            let n = e.attr("notation").unwrap_or("").to_string();
            let body = Box::new(tidy(k));
            if n.contains("strike") {
                M::Cancel(body)
            } else if n.contains("box") {
                M::Boxed(body)
            } else {
                *body
            }
        }
        "mphantom" => M::Phantom(Box::new(tidy(k))),
        "mrow" if e.has_class("boxed") => M::Boxed(Box::new(tidy(k))),
        "mrow" if e.has_class("cancel") => M::Cancel(Box::new(tidy(k))),
        "mrow" => {
            // brackets said to grow with what is between them
            let fence = |c: Option<&El>, form| {
                c.filter(|c| {
                    c.name == "mo"
                        && c.attr("fence") == Some("true")
                        && c.attr("form").is_none_or(|f| f == form)
                })
                .map(El::text)
            };
            let open = fence(e.els().next(), "prefix");
            let close = fence(e.els().last(), "postfix").filter(|_| k.len() > 1);
            if open.is_none() && close.is_none() {
                return tidy(k);
            }
            if open.is_some() {
                k.remove(0);
            }
            if close.is_some() {
                k.pop();
            }
            M::Fence {
                open: open.unwrap_or_default().trim().to_string(),
                close: close.unwrap_or_default().trim().to_string(),
                body: Box::new(tidy(k)),
            }
        }
        _ => tidy(k),
    }
}

#[allow(clippy::boxed_local)] // every caller has a box
fn scripts(base: Box<M>, sub: Option<Box<M>>, sup: Option<Box<M>>, limits: bool) -> M {
    // Word nests a limit above in a limit below
    let (base, sub, sup) = match *base {
        M::Scripts {
            base,
            sub: Some(below),
            sup: None,
            limits: true,
        } if limits && sub.is_none() => (base, Some(below), sup),
        base => (Box::new(base), sub, sup),
    };
    M::Scripts {
        base,
        sub: sub.filter(|m| !m.is_empty()),
        sup: sup.filter(|m| !m.is_empty()),
        limits,
    }
}

/// `munder` and `mover`: an accent when the mark is one.
fn under_over(base: Box<M>, sub: Option<Box<M>>, sup: Option<Box<M>>) -> M {
    let mark = |m: &Option<Box<M>>| match m.as_deref() {
        Some(M::Sym { text, .. }) => {
            let mut c = text.chars();
            match (c.next(), c.next()) {
                (Some(c), None) => accent_char(c),
                _ => None,
            }
        }
        _ => None,
    };
    let base_is_op = matches!(*base, M::Name(_)) || base.kind() == Some(Kind::Big);
    if !base_is_op {
        if let (Some(mark), true) = (mark(&sup), sub.is_none()) {
            return M::Accent {
                stretchy: matches!(mark, '⏞' | '⎴' | '⏜')
                    || matches!(&*base, M::Row(v) if v.len() > 1),
                base,
                mark,
                under: false,
            };
        }
        if let (Some(mark), true) = (mark(&sub), sup.is_none()) {
            return M::Accent {
                base,
                mark: if mark == '¯' { '_' } else { mark },
                under: true,
                stretchy: true,
            };
        }
    }
    scripts(base, sub, sup, true)
}

/// The accents, from the characters MathML and Office Math write them with.
fn accent_char(c: char) -> Option<char> {
    Some(match c {
        '^' | 'ˆ' | '\u{302}' => '^',
        'ˇ' | '\u{30c}' => 'ˇ',
        '~' | '˜' | '\u{303}' => '~',
        '´' | '\u{301}' => '´',
        '`' | '\u{300}' => '`',
        '˙' | '\u{307}' => '˙',
        '¨' | '\u{308}' => '¨',
        '¯' | '‾' | '\u{304}' | '\u{305}' | '_' | '\u{332}' => '¯',
        '˘' | '\u{306}' => '˘',
        '˚' | '\u{30a}' => '˚',
        '→' | '\u{20d7}' => '→',
        '←' | '\u{20d6}' => '←',
        '↔' | '\u{20e1}' => '↔',
        '⏞' | '⏟' | '⎴' | '⎵' | '⏜' => c,
        _ => return None,
    })
}

fn letters(t: &str, var: Var) -> M {
    letters_kind(t, var, Kind::Ord)
}

/// `t` letter by letter, with the style of 𝐀 and ℝ found.
fn letters_kind(t: &str, var: Var, kind: Kind) -> M {
    let mut out: Vec<M> = Vec::new();
    for c in t.chars() {
        let (c, v) = unstyled(c).unwrap_or((c, var));
        let v = if v == Var::Normal { var } else { v };
        if kind == Kind::Num {
            if let Some(M::Sym { text, var, .. }) = out.last_mut() {
                if *var == v {
                    text.push(c);
                    continue;
                }
            }
        }
        out.push(M::Sym {
            text: c.to_string(),
            kind,
            var: v,
        });
    }
    M::row(out)
}

const BIG: &str = "∑∏∐∫∬∭∮∯∰⋀⋁⋂⋃⨀⨁⨂⨄⨆";

/// The symbol `t` with its kind, as TeX sees it.
fn symbol(t: &str) -> M {
    let c = t.chars().next().unwrap_or(' ');
    let single = t.chars().count() == 1;
    if single && BIG.contains(c) {
        return M::sym(t, Kind::Big);
    }
    if single && unstyled(c).is_some() {
        return letters(t, Var::Normal);
    }
    let kind = match get_symbol(t, Mode::Math).map(|s| s.group) {
        _ if NEGATED.iter().any(|(_, n)| *n == c) => Kind::Rel,
        Some(Group::Bin) => Kind::Bin,
        Some(Group::Rel) => Kind::Rel,
        Some(Group::Open) => Kind::Open,
        Some(Group::Close) => Kind::Close,
        Some(Group::Punct) => Kind::Punct,
        _ => match c {
            '−' | '-' | '+' => Kind::Bin,
            '{' | '⟨' => Kind::Open,
            '}' | '⟩' => Kind::Close,
            _ => Kind::Ord,
        },
    };
    M::sym(t, kind)
}

/// A row, with the brackets around a matrix made its own.
fn tidy(items: Vec<M>) -> M {
    let mut out: Vec<M> = Vec::new();
    for m in items {
        if m.is_empty() {
            continue;
        }
        if let (Some(d), [.., before, M::Table { .. } | M::Frac { bar: false, .. }]) =
            (delim_text(&m), out.as_slice())
        {
            if let Some(open) = delim_text(before).filter(|o| closes(o, &d)) {
                let table = out.pop().unwrap();
                out.pop();
                out.push(M::Fence {
                    open,
                    close: d,
                    body: Box::new(table),
                });
                continue;
            }
        }
        out.push(m);
    }
    // cases: a brace with nothing to close it
    if let [.., before, M::Table { .. }] = out.as_slice() {
        if delim_text(before).as_deref() == Some("{") {
            let table = out.pop().unwrap();
            out.pop();
            out.push(M::Fence {
                open: "{".into(),
                close: String::new(),
                body: Box::new(table),
            });
        }
    }
    M::row(out)
}

fn delim_text(m: &M) -> Option<String> {
    match m {
        M::Sym { text, .. } if "()[]{}|‖∥⟨⟩⌈⌉⌊⌋".contains(text.as_str()) => {
            Some(text.replace('∥', "‖"))
        }
        _ => None,
    }
}

fn closes(open: &str, close: &str) -> bool {
    matches!(
        (open, close),
        ("(", ")")
            | ("[", "]")
            | ("{", "}")
            | ("|", "|")
            | ("‖", "‖")
            | ("⟨", "⟩")
            | ("⌈", "⌉")
            | ("⌊", "⌋")
    )
}

// ----- Office Math in --------------------------------------------------------

/// The LaTeX of an `m:oMath` element.
pub fn tex_of_omml(math: &El) -> String {
    to_tex(&om_kids(math))
}

fn om_kids(e: &El) -> M {
    tidy(e.els().map(from_omml).collect())
}

fn om_child(e: &El, name: &str) -> Box<M> {
    Box::new(e.child(name).map_or_else(M::empty, om_kids))
}

/// The value of a property: `<m:fPr><m:type m:val="noBar"/>`.
fn om_prop<'a>(e: &'a El, prop: &str) -> Option<&'a str> {
    let props = e.els().find(|c| c.name.ends_with("Pr"))?;
    let p = props.child(prop)?;
    Some(p.attr("val").unwrap_or("1"))
}

fn from_omml(e: &El) -> M {
    let on = |v: Option<&str>| matches!(v, Some("1" | "on" | "true"));
    match e.name.as_str() {
        "r" => {
            let text: String = e.els().filter(|t| t.name == "t").map(El::text).collect();
            if e.child("rPr").is_some_and(|p| p.child("nor").is_some()) {
                return M::Text(text, Var::Roman);
            }
            let var = match (om_prop(e, "scr"), om_prop(e, "sty")) {
                (Some("double-struck"), _) => Var::Double,
                (Some("script"), _) => Var::Script,
                (Some("fraktur"), _) => Var::Fraktur,
                (Some("sans-serif"), _) => Var::Sans,
                (Some("monospace"), _) => Var::Mono,
                (_, Some("p")) => Var::Roman,
                (_, Some("b")) => Var::Bold,
                (_, Some("bi")) => Var::BoldItalic,
                _ => Var::Normal,
            };
            om_text(&text, var)
        }
        "f" => {
            let (num, den) = (om_child(e, "num"), om_child(e, "den"));
            match om_prop(e, "type") {
                Some("lin" | "skw") => M::Row(vec![*num, M::sym("/", Kind::Ord), *den]),
                t => M::Frac {
                    num,
                    den,
                    bar: t != Some("noBar"),
                },
            }
        }
        "rad" => {
            let index = om_child(e, "deg");
            M::Root {
                body: om_child(e, "e"),
                index: (!on(om_prop(e, "degHide")) && !index.is_empty()).then_some(index),
            }
        }
        "sSup" => scripts(om_child(e, "e"), None, Some(om_child(e, "sup")), false),
        "sSub" => scripts(om_child(e, "e"), Some(om_child(e, "sub")), None, false),
        "sSubSup" => scripts(
            om_child(e, "e"),
            Some(om_child(e, "sub")),
            Some(om_child(e, "sup")),
            false,
        ),
        "sPre" => M::Row(vec![
            scripts(
                Box::new(M::empty()),
                Some(om_child(e, "sub")),
                Some(om_child(e, "sup")),
                false,
            ),
            *om_child(e, "e"),
        ]),
        "nary" => {
            let chr = om_prop(e, "chr").unwrap_or("∫");
            M::Row(vec![
                scripts(
                    Box::new(M::sym(chr, Kind::Big)),
                    Some(om_child(e, "sub")),
                    Some(om_child(e, "sup")),
                    om_prop(e, "limLoc") == Some("undOvr"),
                ),
                *om_child(e, "e"),
            ])
        }
        "d" => {
            let chr = |p, default: &str| match e.els().find(|c| c.name == "dPr") {
                Some(props) => match props.child(p) {
                    Some(c) => c.attr("val").unwrap_or("").to_string(),
                    None => default.to_string(),
                },
                None => default.to_string(),
            };
            let sep = chr("sepChr", "|");
            let mut body = Vec::new();
            for (i, c) in e.els().filter(|c| c.name == "e").enumerate() {
                if i > 0 {
                    body.push(symbol(&sep));
                }
                body.push(om_kids(c));
            }
            M::Fence {
                open: chr("begChr", "("),
                close: chr("endChr", ")"),
                body: Box::new(tidy(body)),
            }
        }
        "m" => {
            let mut align = Vec::new();
            if let Some(mcs) = e.child("mPr").and_then(|p| p.child("mcs")) {
                for mc in mcs.els().filter_map(|c| c.child("mcPr")) {
                    let val = |n: &str| mc.child(n).and_then(|c| c.attr("val"));
                    let n: usize = val("count").and_then(|c| c.parse().ok()).unwrap_or(1);
                    let a = match val("mcJc") {
                        Some("left") => 'l',
                        Some("right") => 'r',
                        _ => 'c',
                    };
                    align.extend(std::iter::repeat_n(a, n.min(64)));
                }
            }
            M::Table {
                rows: e
                    .els()
                    .filter(|r| r.name == "mr")
                    .map(|r| r.els().filter(|c| c.name == "e").map(om_kids).collect())
                    .collect(),
                align,
            }
        }
        "eqArr" => {
            let mut rows = Vec::new();
            for c in e.els().filter(|c| c.name == "e") {
                let items = match om_kids(c) {
                    M::Row(v) => v,
                    m => vec![m],
                };
                let mut row = vec![Vec::new()];
                for m in items {
                    match m {
                        M::Sym { ref text, .. } if text == "&" => row.push(Vec::new()),
                        m => row.last_mut().unwrap().push(m),
                    }
                }
                rows.push(row.into_iter().map(M::row).collect::<Vec<_>>());
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
            M::Table {
                rows,
                align: if cols == 1 {
                    vec!['l']
                } else {
                    (0..cols)
                        .map(|i| if i % 2 == 0 { 'r' } else { 'l' })
                        .collect()
                },
            }
        }
        "acc" => {
            let c = om_prop(e, "chr").and_then(|c| c.chars().next());
            let mark = accent_char(c.unwrap_or('^')).unwrap_or('^');
            let base = om_child(e, "e");
            M::Accent {
                stretchy: matches!(&*base, M::Row(v) if v.len() > 1),
                base,
                mark,
                under: false,
            }
        }
        "bar" => {
            let under = om_prop(e, "pos") != Some("top");
            M::Accent {
                base: om_child(e, "e"),
                mark: if under { '_' } else { '¯' },
                under,
                stretchy: true,
            }
        }
        "groupChr" => {
            let c = om_prop(e, "chr").and_then(|c| c.chars().next());
            let under = om_prop(e, "pos") != Some("top");
            M::Accent {
                base: om_child(e, "e"),
                mark: c.and_then(accent_char).unwrap_or('⏟'),
                under,
                stretchy: true,
            }
        }
        "limLow" => scripts(om_child(e, "e"), Some(om_child(e, "lim")), None, true),
        "limUpp" => scripts(om_child(e, "e"), None, Some(om_child(e, "lim")), true),
        "func" => M::Row(vec![*om_child(e, "fName"), *om_child(e, "e")]),
        "borderBox" => {
            let body = om_child(e, "e");
            if ["strikeBLTR", "strikeTLBR", "strikeH"]
                .iter()
                .any(|p| on(om_prop(e, p)))
            {
                M::Cancel(body)
            } else {
                M::Boxed(body)
            }
        }
        "phant" => {
            let hidden = matches!(om_prop(e, "show"), Some("0" | "off" | "false"));
            let body = om_child(e, "e");
            if hidden {
                M::Phantom(body)
            } else {
                *body
            }
        }
        n if n.ends_with("Pr") => M::empty(),
        _ => om_kids(e),
    }
}

/// The functions with a command of their own in LaTeX.
const NAMES: &[&str] = &[
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim",
    "exp", "gcd", "hom", "inf", "ker", "lg", "lim", "ln", "log", "max", "min", "Pr", "sec", "sin",
    "sinh", "sup", "tan", "tanh",
];

/// The characters of a run, as symbols: numbers and names kept together.
fn om_text(text: &str, var: Var) -> M {
    let trimmed = text.trim();
    if var == Var::Roman
        && trimmed.chars().count() > 1
        && trimmed.chars().all(|c| c.is_alphabetic() || c == ' ')
    {
        return M::Name(trimmed.to_string());
    }
    let mut out: Vec<M> = Vec::new();
    for c in text.chars() {
        match c {
            '\u{200b}' | '\u{2061}'..='\u{2064}' => {}
            ' ' | '\u{a0}' | '\u{2005}' | '\u{2004}' => out.push(M::Space(0.25)),
            '\u{2009}' | '\u{200a}' | '\u{2006}' => out.push(M::Space(1.0 / 6.0)),
            '\u{2002}' => out.push(M::Space(0.5)),
            '\u{2003}' => out.push(M::Space(1.0)),
            '0'..='9' | '.' | ',' => {
                let after =
                    matches!(out.last(), Some(M::Sym { kind: Kind::Num, var: v, .. }) if *v == var);
                if after && c != ',' {
                    if let Some(M::Sym { text, .. }) = out.last_mut() {
                        text.push(c);
                    }
                } else if c == ',' {
                    out.push(M::sym(",", Kind::Punct));
                } else {
                    out.push(M::Sym {
                        text: c.to_string(),
                        kind: Kind::Num,
                        var,
                    });
                }
            }
            c if c.is_alphabetic() || unstyled(c).is_some() => {
                out.push(letters(&c.to_string(), var))
            }
            c => out.push(symbol(&c.to_string())),
        }
    }
    M::row(out)
}

// ----- LaTeX out -------------------------------------------------------------

/// Writes the formula as LaTeX.
pub fn to_tex(m: &M) -> String {
    let mut t = Out::default();
    t.put(m);
    t.0.trim().to_string()
}

#[derive(Default)]
struct Out(String);

impl Out {
    /// Adds `s`, with a space after a command that a letter would join.
    fn add(&mut self, s: &str) {
        if s.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let tail = self.0.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            if tail.len() < self.0.len() && tail.ends_with('\\') && !tail.ends_with("\\\\") {
                self.0.push(' ');
            }
        }
        self.0.push_str(s);
    }

    fn group(&mut self, m: &M) {
        self.0.push('{');
        self.put(m);
        self.0.push('}');
    }

    /// `[3]`, in braces when it has a bracket of its own.
    fn option(&mut self, m: &M) {
        let t = to_tex(m);
        if t.contains(']') {
            self.0.push_str(&format!("[{{{t}}}]"));
        } else {
            self.0.push_str(&format!("[{t}]"));
        }
    }

    /// A script or a base: in braces unless it is one symbol.
    fn arg(&mut self, m: &M) {
        match m {
            M::Sym { text, var, .. } if *var == Var::Normal && text.chars().count() == 1 => {
                self.put(m)
            }
            m => self.group(m),
        }
    }

    fn cmd(&mut self, cmd: &str, m: &M) {
        self.add(cmd);
        self.group(m);
    }

    fn table(&mut self, env: &str, spec: &str, rows: &[Vec<M>]) {
        self.0.push_str(&format!("\\begin{{{env}}}{spec}"));
        for (i, r) in rows.iter().enumerate() {
            if i > 0 {
                self.0.push_str(" \\\\ ");
            }
            for (j, c) in r.iter().enumerate() {
                if j > 0 {
                    self.0.push_str(" & ");
                }
                self.put(c);
            }
        }
        self.0.push_str(&format!("\\end{{{env}}}"));
    }

    fn put(&mut self, m: &M) {
        match m {
            M::Row(v) => {
                for m in v {
                    // a bracket pair of one's own spacing needs no braces
                    self.put(m);
                }
            }
            M::Sym { text, var, .. } => {
                let font = match var {
                    Var::Normal => "",
                    Var::Roman => "\\mathrm",
                    Var::Bold => "\\mathbf",
                    Var::BoldItalic => "\\boldsymbol",
                    Var::Double => "\\mathbb",
                    Var::Script => "\\mathcal",
                    Var::Fraktur => "\\mathfrak",
                    Var::Sans => "\\mathsf",
                    Var::Mono => "\\mathtt",
                };
                let upright = *var == Var::Roman && !text.chars().any(|c| c.is_ascii_alphabetic());
                if font.is_empty() || upright {
                    for c in text.chars() {
                        self.add(&tex_char(c));
                    }
                } else {
                    let t: String = text.chars().map(tex_char).collect();
                    self.add(&format!("{font}{{{t}}}"));
                }
            }
            M::Name(n) => {
                if NAMES.contains(&n.as_str()) {
                    self.add(&format!("\\{n}"));
                } else {
                    let n = n.replace(' ', "\\,");
                    self.add(&format!("\\operatorname{{{n}}}"));
                }
            }
            M::Text(t, var) => {
                let mut s = String::new();
                for c in t.chars() {
                    match c {
                        '\\' => s.push_str("\\textbackslash{}"),
                        '{' | '}' | '$' | '%' | '#' | '&' | '_' => {
                            s.push('\\');
                            s.push(c);
                        }
                        '^' => s.push_str("\\textasciicircum{}"),
                        '~' => s.push_str("\\textasciitilde{}"),
                        c => s.push(c),
                    }
                }
                let cmd = match var {
                    Var::Bold | Var::BoldItalic => "textbf",
                    Var::Mono => "texttt",
                    Var::Sans => "textsf",
                    _ => "text",
                };
                self.add(&format!("\\{cmd}{{{s}}}"));
            }
            M::Space(w) => self.add(match w {
                w if *w < 0.0 => "\\!",
                w if *w < 0.1 => "",
                w if *w < 0.2 => "\\,",
                w if *w < 0.24 => "\\:",
                w if *w < 0.4 => "\\ ",
                w if *w < 0.8 => "\\enspace ",
                w if *w < 1.6 => "\\quad ",
                _ => "\\qquad ",
            }),
            M::Frac { num, den, bar } => {
                if *bar {
                    self.cmd("\\frac", num);
                    self.group(den);
                } else {
                    self.add("\\genfrac{}{}{0pt}{}");
                    self.group(num);
                    self.group(den);
                }
            }
            M::Root { body, index } => {
                self.add("\\sqrt");
                if let Some(i) = index {
                    self.option(i);
                }
                self.group(body);
            }
            M::Scripts {
                base,
                sub,
                sup,
                limits,
            } => {
                let natural = match &**base {
                    M::Name(n) => matches!(
                        n.as_str(),
                        "lim" | "max" | "min" | "sup" | "inf" | "det" | "gcd" | "Pr"
                    ),
                    M::Sym {
                        text,
                        kind: Kind::Big,
                        ..
                    } => !text.contains(['∫', '∬', '∭', '∮', '∯', '∰']),
                    M::Accent { mark, .. } => "⏞⏟⎴⎵".contains(*mark),
                    _ => false,
                };
                match &**base {
                    M::Name(n) if *limits && !NAMES.contains(&n.as_str()) => {
                        self.add(&format!("\\operatorname*{{{}}}", n.replace(' ', "\\,")));
                    }
                    M::Name(_) => self.put(base),
                    b if b.kind() == Some(Kind::Big) => {
                        self.put(b);
                        if *limits && !natural {
                            self.add("\\limits");
                        }
                    }
                    b if natural => self.put(b),
                    b if *limits => {
                        // x over a relation
                        let arrow = matches!(b, M::Sym { text, .. } if text == "→");
                        if arrow {
                            self.add("\\xrightarrow");
                            if let Some(s) = sub {
                                self.option(s);
                            }
                            self.group(sup.as_deref().unwrap_or(&M::empty()));
                            return;
                        }
                        for (s, cmd) in [(sub, "\\underset"), (sup, "\\overset")] {
                            if let Some(s) = s {
                                self.cmd(cmd, s);
                                self.0.push('{');
                            }
                        }
                        self.put(b);
                        for s in [sub, sup] {
                            if s.is_some() {
                                self.0.push('}');
                            }
                        }
                        return;
                    }
                    M::Row(v) if v.is_empty() => self.0.push_str("{}"),
                    // \mathbb{R}^n
                    b @ M::Sym { text, .. } if text.chars().count() == 1 => self.put(b),
                    b => self.arg(b),
                }
                if let Some(s) = sub {
                    self.0.push('_');
                    self.arg(s);
                }
                if let Some(s) = sup {
                    let primes = match &**s {
                        M::Sym { text, .. } => prime_count(text),
                        M::Row(v) => v
                            .iter()
                            .map(|m| match m {
                                M::Sym { text, .. } => prime_count(text),
                                _ => None,
                            })
                            .sum::<Option<usize>>(),
                        _ => None,
                    };
                    match primes {
                        Some(n) if n > 0 => self.0.push_str(&"'".repeat(n)),
                        _ => {
                            self.0.push('^');
                            self.arg(s);
                        }
                    }
                }
            }
            M::Accent {
                base,
                mark,
                under,
                stretchy,
            } => {
                let cmd = match (mark, under, stretchy) {
                    ('^', _, true) => "\\widehat",
                    ('^', _, false) => "\\hat",
                    ('ˇ', _, _) => "\\check",
                    ('~', _, true) => "\\widetilde",
                    ('~', _, false) => "\\tilde",
                    ('´', _, _) => "\\acute",
                    ('`', _, _) => "\\grave",
                    ('˙', _, _) => "\\dot",
                    ('¨', _, _) => "\\ddot",
                    ('¯', _, true) => "\\overline",
                    ('¯', _, false) => "\\bar",
                    ('_', _, _) => "\\underline",
                    ('˘', _, _) => "\\breve",
                    ('˚', _, _) => "\\mathring",
                    ('→', true, _) => "\\underrightarrow",
                    ('→', false, true) => "\\overrightarrow",
                    ('→', false, false) => "\\vec",
                    ('←', true, _) => "\\underleftarrow",
                    ('←', false, _) => "\\overleftarrow",
                    ('↔', true, _) => "\\underleftrightarrow",
                    ('↔', false, _) => "\\overleftrightarrow",
                    ('⏞' | '⎴' | '⏜', _, _) => "\\overbrace",
                    _ => "\\underbrace",
                };
                self.cmd(cmd, base);
            }
            M::Fence { open, close, body } => {
                if let M::Table { rows, align } = &**body {
                    let env = match (open.as_str(), close.as_str()) {
                        ("(", ")") => "pmatrix",
                        ("[", "]") => "bmatrix",
                        ("{", "}") => "Bmatrix",
                        ("|", "|") => "vmatrix",
                        ("‖", "‖") => "Vmatrix",
                        ("{", "") => "cases",
                        _ => "",
                    };
                    if !env.is_empty() && (env != "cases" || align.len() <= 2) {
                        return self.table(env, "", rows);
                    }
                }
                if let (
                    M::Frac {
                        num,
                        den,
                        bar: false,
                    },
                    "(",
                    ")",
                ) = (&**body, open.as_str(), close.as_str())
                {
                    self.cmd("\\binom", num);
                    self.group(den);
                    return;
                }
                let d = |s: &str| match s {
                    "" => ".".to_string(),
                    "‖" => "\\|".to_string(),
                    s => s.chars().map(tex_char).collect(),
                };
                self.add("\\left");
                self.add(&d(open));
                self.0.push(' ');
                self.put(body);
                self.add(" \\right");
                self.add(&d(close));
            }
            M::Table { rows, align } => {
                if is_aligned(align) {
                    self.table("aligned", "", rows);
                } else if align.iter().all(|a| *a == 'c') {
                    self.table("matrix", "", rows);
                } else {
                    let spec: String = align.iter().collect();
                    self.table("array", &format!("{{{spec}}}"), rows);
                }
            }
            M::Boxed(b) => self.cmd("\\boxed", b),
            M::Cancel(b) => self.cmd("\\cancel", b),
            M::Phantom(b) => self.cmd("\\phantom", b),
        }
    }
}

fn prime_count(text: &str) -> Option<usize> {
    text.chars()
        .map(|c| match c {
            '′' | '\'' | '’' => Some(1),
            '″' => Some(2),
            '‴' => Some(3),
            _ => None,
        })
        .sum()
}

/// A character in LaTeX math.
fn tex_char(c: char) -> String {
    let known = match c {
        '{' => "\\{",
        '}' => "\\}",
        '%' => "\\%",
        '#' => "\\#",
        '&' => "\\&",
        '$' => "\\$",
        '_' => "\\_",
        '\\' => "\\backslash",
        '^' => "\\hat{}",
        '~' => "\\sim",
        '−' => "-",
        '∗' => "*",
        '‖' => "\\|",
        '…' => "\\ldots",
        '⋯' => "\\cdots",
        '→' => "\\to",
        '⟨' => "\\langle",
        '⟩' => "\\rangle",
        '′' => "'",
        '″' => "''",
        '·' | '⋅' => "\\cdot",
        '≠' => "\\neq",
        '≤' => "\\leq",
        '≥' => "\\geq",
        '∉' => "\\notin",
        '∑' => "\\sum",
        '∏' => "\\prod",
        '∐' => "\\coprod",
        '∫' => "\\int",
        '∬' => "\\iint",
        '∭' => "\\iiint",
        '∮' => "\\oint",
        '∯' => "\\oiint",
        '∰' => "\\oiiint",
        '⋂' => "\\bigcap",
        '⋃' => "\\bigcup",
        '⋀' => "\\bigwedge",
        '⋁' => "\\bigvee",
        '⨁' => "\\bigoplus",
        '⨂' => "\\bigotimes",
        '⨀' => "\\bigodot",
        '∅' => "\\emptyset",
        'ϵ' => "\\epsilon",
        'ε' => "\\varepsilon",
        'ϕ' => "\\phi",
        'φ' => "\\varphi",
        'ℏ' => "\\hbar",
        '⇒' => "\\Rightarrow",
        '⇔' => "\\Leftrightarrow",
        '∣' => "\\mid",
        '¬' => "\\neg",
        '∧' => "\\land",
        '∨' => "\\lor",
        '\u{338}' => "\\not",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    if c.is_ascii() {
        return c.to_string();
    }
    if let Some((_, _)) = NEGATED.iter().find(|(_, n)| *n == c) {
        let plain = NEGATED.iter().find(|(_, n)| *n == c).unwrap().0;
        return format!("\\not{}", tex_char(plain));
    }
    match get_symbol_by_codepoint(c, Mode::Math) {
        Some(s) if s.name.starts_with('\\') && !s.name.contains('@') => s.name.to_string(),
        _ => c.to_string(),
    }
}

/// The formulas of a node list, for the tests.
#[cfg(test)]
pub fn parse_xml(xml: &str) -> El {
    let ns = "xmlns:m=\"m\" xmlns:w=\"w\"";
    let xml = xml.replacen("<m:oMath>", &format!("<m:oMath {ns}>"), 1);
    match crate::dom::from_xml(&xml) {
        Ok(e) => e,
        Err(e) => panic!("{e}\n{xml}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: &[&str] = &[
        "E = mc^2",
        "x=\\frac{-b\\pm\\sqrt{b^2-4ac}}{2a}",
        "\\sum_{i=1}^{n} i = \\frac{n(n+1)}{2}",
        "\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}",
        "\\lim_{x\\to 0} \\frac{\\sin x}{x} = 1",
        "\\begin{pmatrix}1&2\\\\3&4\\end{pmatrix}",
        "f(x)=\\begin{cases}1&x>0\\\\0&\\text{otherwise}\\end{cases}",
        "\\begin{aligned}a&=b+c\\\\d&=e\\end{aligned}",
        "\\hat{x}+\\vec{v}+\\overline{ab}+\\widetilde{abc}",
        "\\underbrace{a+b}_{n}",
        "\\binom{n}{k}",
        "\\xrightarrow[a]{b}",
        "f'(x)+g''",
        "a\\ne b, a\\notin B, a \\not\\subset C",
        "\\mathbb{R}^n \\mathcal{L} \\mathfrak{g} \\mathbf{v} \\mathrm{d}x",
        "\\left(\\frac{a}{b}\\right]",
        "\\left\\|x\\right\\| + \\left| y \\right|",
        "\\sqrt[3]{x}",
        "\\boxed{x} \\cancel{y}",
        "\\operatorname*{argmax}_x \\operatorname{Tr}(A)",
        "\\alpha\\beta\\gamma\\Omega\\varepsilon\\partial\\nabla",
        "\\prod_{k} \\bigcup_{i} A_i \\cap B",
        "3.14 \\times 10^{-5}",
        "a < b > c \\& d",
        "\\forall x \\exists y: x \\in y \\land \\neg z",
        "{}^{14}C",
        "\\ce{H2O}",
    ];

    #[test]
    fn formulas_survive_mathml_and_office_math() {
        for tex in SAMPLES {
            for display in [false, true] {
                let m = from_tex(tex, display).unwrap_or_else(|e| panic!("{tex}: {e}"));
                let mathml = to_mathml(&m, tex, display);
                let dom = crate::dom::from_xml(&mathml).unwrap_or_else(|e| panic!("{e}: {mathml}"));
                assert_eq!(tex_of_mathml(&dom), *tex);
                let direct = to_tex(&from_mathml(&dom));
                let omml = to_omml(&m);
                let word = tex_of_omml(&parse_xml(&omml));
                eprintln!("{tex}\n   mathml {direct}\n   word   {word}");
                for back in [&direct, &word] {
                    let again =
                        from_tex(back, display).unwrap_or_else(|e| panic!("{tex} -> {back}: {e}"));
                    // stable once it has been through once
                    let twice = tex_of_omml(&parse_xml(&to_omml(&again)));
                    assert_eq!(twice, word, "{tex} -> {back}");
                }
            }
        }
    }

    #[test]
    fn every_symbol_reads_back() {
        for c in (0x391..0x3f6).chain(0x2190..0x22ff) {
            let c = char::from_u32(c).unwrap();
            let tex = tex_char(c);
            if tex.starts_with('\\') {
                assert!(ratex_parser::parse(&tex).is_ok(), "{c} {tex}");
            }
        }
    }

    #[test]
    fn bad_latex_is_an_error() {
        assert!(from_tex("\\frac{a", false).is_err());
    }
}
