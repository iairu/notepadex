//! What a line is searched for: the filters, which hide lines, and the
//! highlight rules, which colour them.

/// Text or a regular expression, compiled once.
#[derive(Debug, Clone)]
pub struct Pattern {
    pub text: String,
    pub regex: bool,
    pub match_case: bool,
    compiled: Compiled,
}

#[derive(Debug, Clone)]
enum Compiled {
    /// Nothing to look for: matches no line.
    Empty,
    Plain(String),
    Regex(Box<fancy_regex::Regex>),
    /// Not a regular expression: why.
    Invalid(String),
}

impl PartialEq for Pattern {
    fn eq(&self, o: &Pattern) -> bool {
        (&self.text, self.regex, self.match_case) == (&o.text, o.regex, o.match_case)
    }
}

impl Pattern {
    pub fn new(text: &str, regex: bool, match_case: bool) -> Pattern {
        let compiled = if text.is_empty() {
            Compiled::Empty
        } else if !regex && match_case {
            Compiled::Plain(text.to_string())
        } else {
            let mut source = if regex {
                text.to_string()
            } else {
                fancy_regex::escape(text).into_owned()
            };
            if !match_case {
                source = format!("(?i:{source})");
            }
            match fancy_regex::Regex::new(&source) {
                Ok(r) => Compiled::Regex(Box::new(r)),
                Err(e) => Compiled::Invalid(e.to_string()),
            }
        };
        Pattern {
            text: text.to_string(),
            regex,
            match_case,
            compiled,
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self.compiled, Compiled::Empty)
    }

    /// Why the regular expression cannot be used.
    pub fn error(&self) -> Option<&str> {
        match &self.compiled {
            Compiled::Invalid(e) => Some(e),
            _ => None,
        }
    }

    pub fn matches(&self, line: &str) -> bool {
        match &self.compiled {
            Compiled::Plain(p) => line.contains(p.as_str()),
            Compiled::Regex(r) => r.is_match(line).unwrap_or(false),
            Compiled::Empty | Compiled::Invalid(_) => false,
        }
    }

    /// Where the matches are, in bytes; empty matches are left out.
    pub fn find_all(&self, line: &str) -> Vec<(usize, usize)> {
        match &self.compiled {
            Compiled::Plain(p) => line
                .match_indices(p.as_str())
                .map(|(i, m)| (i, i + m.len()))
                .collect(),
            Compiled::Regex(r) => r
                .find_iter(line)
                .map_while(Result::ok)
                .map(|m| (m.start(), m.end()))
                .filter(|(a, b)| a < b)
                .take(1000)
                .collect(),
            Compiled::Empty | Compiled::Invalid(_) => Vec::new(),
        }
    }
}

/// A condition on the lines that are shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub pattern: Pattern,
    /// Hides the lines it matches, instead of the others.
    pub exclude: bool,
    pub enabled: bool,
}

impl Filter {
    fn acts(&self) -> bool {
        self.enabled && !self.pattern.is_empty() && self.pattern.error().is_none()
    }
}

/// Whether the filters show an entry of these lines: one line matches one
/// of the including filters (when there are any), and no line matches an
/// excluding one.
pub fn shows<'a>(filters: &[Filter], lines: impl Iterator<Item = &'a str> + Clone) -> bool {
    let mut including = false;
    let mut included = false;
    for f in filters.iter().filter(|f| f.acts()) {
        if f.exclude {
            if lines.clone().any(|l| f.pattern.matches(l)) {
                return false;
            }
        } else {
            including = true;
            included = included || lines.clone().any(|l| f.pattern.matches(l));
        }
    }
    included || !including
}

/// A colour for the lines (or the parts of them) that match.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub pattern: Pattern,
    pub enabled: bool,
    /// The whole line, rather than the match alone.
    pub whole_line: bool,
    /// The background, `0xRRGGBB`.
    pub colour: u32,
}

/// A range of a line and its background colour.
pub type Span = (usize, usize, u32);

/// The colours of a line: the background of the whole line, and of parts
/// of it (in bytes). The first rule that matches wins.
pub fn colours(rules: &[Highlight], line: &str) -> (Option<u32>, Vec<Span>) {
    let mut whole = None;
    let mut parts: Vec<Span> = Vec::new();
    for r in rules.iter().filter(|r| r.enabled) {
        if r.whole_line {
            if whole.is_none() && r.pattern.matches(line) {
                whole = Some(r.colour);
            }
            continue;
        }
        for (a, b) in r.pattern.find_all(line) {
            if !parts.iter().any(|p| a < p.1 && p.0 < b) {
                parts.push((a, b, r.colour));
            }
        }
    }
    parts.sort_unstable();
    (whole, parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(text: &str, exclude: bool) -> Filter {
        Filter {
            pattern: Pattern::new(text, false, false),
            exclude,
            enabled: true,
        }
    }

    #[test]
    fn patterns() {
        assert!(Pattern::new("a.b", false, false).matches("xA.Bx"));
        assert!(!Pattern::new("a.b", false, false).matches("xaxbx"));
        assert!(!Pattern::new("a.b", false, true).matches("xA.Bx"));
        assert!(Pattern::new("a.b", true, false).matches("xAxBx"));
        assert!(Pattern::new("CHYBA č", false, false).matches("chyba Č"));
        assert!(!Pattern::new("", false, false).matches("x"));
        let bad = Pattern::new("(", true, false);
        assert!(bad.error().is_some() && !bad.matches("("));
        assert_eq!(
            Pattern::new("ab", false, false).find_all("ab éAB"),
            vec![(0, 2), (5, 7)]
        );
        assert!(Pattern::new("x*", true, false).find_all("abc").is_empty());
    }

    #[test]
    fn filters_include_and_exclude() {
        let entry = ["ERROR boom", "  at main.rs"];
        let s = |f: &[Filter]| shows(f, entry.iter().copied());
        assert!(s(&[]));
        assert!(s(&[filter("main.rs", false)]), "any line of the entry");
        assert!(s(&[filter("nope", false), filter("boom", false)]), "either");
        assert!(!s(&[filter("nope", false)]));
        assert!(!s(&[filter("boom", false), filter("main", true)]));
        let mut off = filter("boom", true);
        off.enabled = false;
        assert!(s(&[off]));
        let bad = Filter {
            pattern: Pattern::new("(", true, false),
            exclude: false,
            enabled: true,
        };
        assert!(s(&[bad]), "a filter being typed hides nothing");
    }

    #[test]
    fn highlights() {
        let h = |t: &str, whole_line, colour| Highlight {
            pattern: Pattern::new(t, false, false),
            enabled: true,
            whole_line,
            colour,
        };
        let rules = [
            h("ab", false, 1),
            h("bc", false, 2),
            h("x", true, 3),
            h("a", true, 4),
        ];
        assert_eq!(
            colours(&rules, "abc bc"),
            (Some(4), vec![(0, 2, 1), (4, 6, 2)])
        );
    }
}
