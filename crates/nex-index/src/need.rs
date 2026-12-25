//! What a search cannot match without.

use crate::signature::{Gram, Signature, Window};
use crate::Maker;
use fancy_regex::{AstNode, BacktrackingControlVerb, Expr, LookAround};

/// The sequences of three characters every match of a pattern has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    Gram(Gram),
    /// All of these; none at all: any text may match.
    All(Vec<Need>),
    /// At least one of these.
    Any(Vec<Need>),
}

/// So many sequences of one pattern are looked for: more rule out nothing.
const ENOUGH: usize = 64;

impl Need {
    const NOTHING: Need = Need::All(Vec::new());

    /// The need of a regular expression, as fancy-regex reads it. One that
    /// is not understood needs nothing.
    pub fn of_pattern(pattern: &str) -> Need {
        let Ok(tree) = Expr::parse_tree(pattern) else {
            return Need::NOTHING;
        };
        // `(*ACCEPT)` ends a match before the rest of the pattern
        let accepts = |e: &Expr| {
            matches!(
                e,
                Expr::BacktrackingControlVerb(BacktrackingControlVerb::Accept)
            )
        };
        if tree.expr.has_descendant_or_self(accepts) {
            return Need::NOTHING;
        }
        let mut found = Finder::default();
        found.walk(&tree.expr);
        found.end()
    }

    /// Whether every text may match.
    pub fn is_nothing(&self) -> bool {
        matches!(self, Need::All(of) if of.is_empty())
    }

    /// Whether a text with this signature may match; false is certain.
    pub fn met_by(&self, signature: &Signature) -> bool {
        match self {
            Need::Gram(g) => signature.has(*g),
            Need::All(of) => of.iter().all(|n| n.met_by(signature)),
            Need::Any(of) => of.iter().any(|n| n.met_by(signature)),
        }
    }

    /// [`Need::met_by`] for a text at hand.
    pub fn met_by_text(&self, text: &str) -> bool {
        self.met_by(&Maker::default().make(text))
    }
}

#[derive(Default)]
struct Finder {
    needs: Vec<Need>,
    /// The characters matched one after the other up to here.
    window: Window,
}

impl Finder {
    fn need(&mut self, need: Need) {
        if self.needs.len() < ENOUGH && !need.is_nothing() && !self.needs.contains(&need) {
            self.needs.push(need);
        }
    }

    /// Something else than known characters may be matched here.
    fn gap(&mut self) {
        self.window = Window::default();
    }

    fn end(mut self) -> Need {
        match self.needs.len() {
            1 => self.needs.remove(0),
            _ => Need::All(self.needs),
        }
    }

    /// (What is not named here is a gap that needs nothing.)
    fn walk(&mut self, e: &Expr) {
        match e {
            Expr::Literal { val, .. } => {
                for c in val.chars() {
                    if let Some(gram) = self.window.push(c) {
                        self.need(Need::Gram(gram));
                    }
                }
            }
            Expr::Concat(parts) => parts.iter().for_each(|p| self.walk(p)),
            Expr::Group(inner) => self.walk(inner),
            Expr::AtomicGroup(inner) => self.walk(inner),
            Expr::AstNode(AstNode::AstGroup { inner, .. }, _) => self.walk(inner),
            Expr::Alt(parts) => {
                let each: Vec<Need> = parts.iter().map(apart).collect();
                if !each.iter().any(Need::is_nothing) {
                    self.need(Need::Any(each));
                }
                self.gap();
            }
            Expr::Repeat { child, lo, .. } => {
                if *lo > 0 {
                    self.need(apart(child));
                }
                self.gap();
            }
            // no characters of their own: those before and after touch
            Expr::Empty | Expr::Assertion(_) | Expr::KeepOut => {}
            Expr::LookAround(inner, LookAround::LookAhead | LookAround::LookBehind) => {
                self.need(apart(inner));
            }
            Expr::LookAround(..) => {}
            _ => self.gap(),
        }
    }
}

/// The need of a part, whatever is around it.
fn apart(e: &Expr) -> Need {
    let mut f = Finder::default();
    f.walk(e);
    f.end()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gram(three: &str) -> Need {
        let mut w = Window::default();
        Need::Gram(three.chars().filter_map(|c| w.push(c)).next().unwrap())
    }

    fn all(grams: &[&str]) -> Need {
        Need::All(grams.iter().map(|g| gram(g)).collect())
    }

    #[test]
    fn plain_text() {
        assert_eq!(Need::of_pattern("(?mRi)Main"), all(&["mai", "ain"]));
        assert_eq!(
            Need::of_pattern(r"(?mR)(?<![\w])main(?![\w])"),
            all(&["mai", "ain"])
        );
        assert_eq!(Need::of_pattern(r"a\.b"), gram("a.b"));
        assert_eq!(Need::of_pattern("žltý"), all(&["ŽLT", "ltý"]));
        assert!(Need::of_pattern("ab").is_nothing());
    }

    #[test]
    fn regular_expressions() {
        for (pattern, need) in [
            (r"fn\s+main", all(&["mai", "ain"])),
            (r"(\bfoo)(bar)?", gram("foo")),
            (r"(?:abc){2,}", gram("abc")),
            (r"^abc$", gram("abc")),
            (r"ab(?=xyz)c", all(&["xyz", "abc"])),
            (r"abc(?!xyz)", gram("abc")),
            ("abc|def", Need::Any(vec![gram("abc"), gram("def")])),
            (r"(?<n>abc)\k<n>", gram("abc")),
        ] {
            assert_eq!(Need::of_pattern(pattern), need, "{pattern}");
        }
        for nothing in [
            "",
            "^",
            "(abc)?",
            "(abc)*",
            "abc|",
            "abc|x",
            "[abc]{9}",
            "a.b.c",
            "(?!abc)",
            "ab(*ACCEPT)cde",
            "(unclosed",
            r"a\wbc",
        ] {
            assert!(Need::of_pattern(nothing).is_nothing(), "{nothing}");
        }
    }

    /// What a pattern matches is never ruled out.
    #[test]
    fn matches_are_never_ruled_out() {
        let texts = [
            "",
            "a",
            "ab",
            "abc",
            "ABC def",
            "abcabcabc",
            "fn  Main() {}\r\n",
            "xabcy\nxyz",
            "\u{212A}ilo ſtraße ΣΑΣ σας",
            "žltý KÔŇ",
            "日本語のテキスト",
            "foobar foo bar",
            "one\r\ntwo\rthree\n\nfour",
            "a.b*c(d)[e]{f}",
            "tab\tand\u{a0}space",
            "abxyzc",
        ];
        let patterns = [
            "kilo",
            "strasse",
            "straße",
            "σας",
            "ŽLTÝ",
            "kôň",
            "日本語",
            "本語の",
            "foo(bar)?",
            "(foo|bar) ?foo",
            "(?:ab|abc)+",
            "abc{2}",
            "(?:abc){3}",
            r"one\r\ntwo",
            r"^two$",
            r"(?<=foo)bar",
            r"foo\Kbar",
            r"(?>abc|ab)c?",
            r"(abc)\1",
            r"(?(?=abc)abc|def)",
            r"\Bbar\b",
            r"a\.b\*c",
            "main|two",
            "(?x) a b c # abc",
            "(?-i)ABC",
            r"(?s)abc.def",
            r"x?abc",
            r"(?:x|)abc",
            r"(?=.*def)abc",
            r"(?!x)abc",
            "abc|def|",
            r"\x61bc",
            r"(?<n>foo)bar(?:\g<n>)?",
            "one\\Rtwo",
            "(?~xyz)abc",
        ];
        let mut matched = 0;
        for p in patterns {
            for flags in ["(?mRi)", "(?mR)", "(?mRis)"] {
                let pattern = format!("{flags}{p}");
                let Ok(re) = fancy_regex::Regex::new(&pattern) else {
                    continue;
                };
                let need = Need::of_pattern(&pattern);
                for t in texts {
                    if re.is_match(t).unwrap_or(false) {
                        matched += 1;
                        assert!(need.met_by_text(t), "{pattern} in {t:?}");
                    }
                }
            }
        }
        assert!(matched > 100, "{matched}");
    }

    #[test]
    fn rules_out() {
        let text = "The quick brown fox jumps over the lazy dog";
        for absent in ["needle", "quick red", "dogs and cats"] {
            assert!(!Need::of_pattern(absent).met_by_text(text), "{absent}");
        }
        assert!(!Need::of_pattern("needle").met_by_text("ne"));
    }
}
