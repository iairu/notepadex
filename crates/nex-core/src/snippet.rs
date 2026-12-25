//! Snippet bodies: text with places to fill in, in the syntax of the
//! Language Server Protocol, which VS Code, Zed and their extensions share.
//!
//! * `$1`, `${1}`: a place to fill in; the same number again repeats it;
//! * `${1:text}`: with something in it, which may have places itself;
//! * `${1|one,two|}`: with a choice;
//! * `$0`: where the caret ends up;
//! * `$NAME`, `${NAME}`, `${NAME:text}`: a variable, with what stands for one
//!   that has no value. A name nobody knows stays as it is written, so a
//!   shell or PHP snippet need not hide every `$`;
//! * `\$`, `\}` and `\\` are the characters themselves.
//!
//! The `/regex/format/` some have after a name is read and left out.

/// Nested deeper than this, a placeholder is plain text.
const DEEPEST: usize = 16;

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Text(String),
    Stop {
        number: u32,
        inner: Vec<Node>,
        choices: Vec<String>,
    },
    Variable {
        name: String,
        inner: Option<Vec<Node>>,
        /// How it was written.
        source: String,
    },
}

/// A snippet's body, read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Template(Vec<Node>);

/// A place to fill in, in the rendered text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stop {
    /// 0 is the last one.
    pub number: u32,
    /// Bytes of the text.
    pub start: usize,
    pub end: usize,
    /// The stop it is in, by its index.
    pub parent: Option<usize>,
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rendered {
    pub text: String,
    /// By where they start; one comes before those in it.
    pub stops: Vec<Stop>,
}

impl Rendered {
    /// The number to go to first: the lowest, `$0` after all others.
    pub fn first(&self) -> Option<u32> {
        self.stops
            .iter()
            .map(|s| s.number)
            .min_by_key(|n| n.checked_sub(1).unwrap_or(u32::MAX))
    }
}

/// How a snippet is put into a text.
pub struct Style<'a> {
    pub eol: &'a str,
    /// In front of every line but the first.
    pub indent: &'a str,
    /// What a tab at the start of a line becomes.
    pub tab: &'a str,
    /// The value of a variable: none for one that nobody knows, empty for
    /// one that has no value now.
    pub variable: &'a dyn Fn(&str) -> Option<String>,
}

impl Default for Style<'_> {
    fn default() -> Self {
        Style {
            eol: "\n",
            indent: "",
            tab: "\t",
            variable: &|_| None,
        }
    }
}

impl Template {
    pub fn parse(body: &str) -> Template {
        let chars: Vec<char> = body.replace("\r\n", "\n").chars().collect();
        let mut p = Parser { chars, at: 0 };
        Template(p.nodes(0))
    }

    pub fn render(&self, style: &Style) -> Rendered {
        let mut r = Renderer {
            style,
            defaults: Vec::new(),
            out: Rendered::default(),
            line_start: false,
            depth: 0,
        };
        collect(&self.0, &mut r.defaults);
        r.nodes(&self.0, None);
        r.out
    }
}

/// The first content of each number, for the places that repeat it.
fn collect<'a>(nodes: &'a [Node], out: &mut Vec<(u32, &'a [Node])>) {
    for n in nodes {
        match n {
            Node::Stop { number, inner, .. } => {
                if !inner.is_empty() && !out.iter().any(|(n, _)| n == number) {
                    out.push((*number, inner));
                }
                collect(inner, out);
            }
            Node::Variable { inner, .. } => collect(inner.as_deref().unwrap_or_default(), out),
            Node::Text(_) => {}
        }
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        self.at += is as usize;
        is
    }

    fn number(&mut self) -> Option<u32> {
        let mut n = None;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            n = Some(n.unwrap_or(0u32).saturating_mul(10).saturating_add(d));
            self.at += 1;
        }
        n
    }

    fn name(&mut self) -> Option<String> {
        let from = self.at;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.at += 1;
        }
        (self.at > from).then(|| self.chars[from..self.at].iter().collect())
    }

    /// The nodes up to the end, or up to the `}` that closes what they are
    /// in, which is left to the caller.
    fn nodes(&mut self, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        let mut text = String::new();
        while let Some(c) = self.peek() {
            if c == '}' && depth > 0 {
                break;
            }
            let from = self.at;
            self.at += 1;
            match c {
                '\\' => match self.peek() {
                    Some(n @ ('$' | '}' | '\\')) => {
                        text.push(n);
                        self.at += 1;
                    }
                    _ => text.push(c),
                },
                '$' if depth < DEEPEST => match self.place(from, depth) {
                    Some(nodes) => {
                        if !text.is_empty() {
                            out.push(Node::Text(std::mem::take(&mut text)));
                        }
                        out.extend(nodes);
                    }
                    None => {
                        self.at = from + 1;
                        text.push(c);
                    }
                },
                _ => text.push(c),
            }
        }
        if !text.is_empty() {
            out.push(Node::Text(text));
        }
        out
    }

    /// What follows the `$` at `from`; none when it is just a `$`.
    fn place(&mut self, from: usize, depth: usize) -> Option<Vec<Node>> {
        let braces = self.eat('{');
        let number = self.number();
        let name = match number {
            Some(_) => None,
            None => Some(self.name()?),
        };
        let mut inner = None;
        let mut choices = Vec::new();
        if braces {
            match self.peek()? {
                '}' => {}
                ':' => {
                    self.at += 1;
                    let mut nodes = vec![Node::Text(self.chars[from..self.at].iter().collect())];
                    let content = self.nodes(depth + 1);
                    if self.peek().is_none() {
                        // never closed: not read again, there may be many
                        nodes.extend(content);
                        return Some(nodes);
                    }
                    inner = Some(content);
                }
                '|' if number.is_some() => {
                    self.at += 1;
                    choices = self.choices()?;
                    inner = choices.first().map(|c| vec![Node::Text(c.clone())]);
                }
                '/' => self.skip_transform(),
                _ => return None,
            }
            if !self.eat('}') {
                return None;
            }
        }
        Some(vec![match (number, name) {
            (Some(number), _) => Node::Stop {
                number,
                inner: inner.unwrap_or_default(),
                choices,
            },
            (None, name) => Node::Variable {
                name: name?,
                inner,
                source: self.chars[from..self.at].iter().collect(),
            },
        }])
    }

    /// `one,two|`
    fn choices(&mut self) -> Option<Vec<String>> {
        let mut out = vec![String::new()];
        loop {
            let c = self.peek()?;
            self.at += 1;
            let last = out.last_mut()?;
            match c {
                '|' => break,
                ',' => out.push(String::new()),
                '\\' => match self.peek() {
                    Some(n @ (',' | '|' | '\\' | '$' | '}')) => {
                        last.push(n);
                        self.at += 1;
                    }
                    _ => last.push(c),
                },
                _ => last.push(c),
            }
        }
        out.retain(|c| !c.is_empty());
        Some(out)
    }

    /// `/regex/format/options`, up to the closing brace.
    fn skip_transform(&mut self) {
        let (mut slashes, mut open) = (0, 0);
        while let Some(c) = self.peek() {
            match c {
                '\\' => self.at += 1,
                '/' if open == 0 => slashes += 1,
                // `${1:/upcase}` in the format; in the regex they are its own
                '{' if slashes == 2 => open += 1,
                '}' if slashes == 2 && open > 0 => open -= 1,
                '}' if slashes >= 3 => return,
                _ => {}
            }
            self.at += 1;
        }
    }
}

struct Renderer<'a> {
    style: &'a Style<'a>,
    defaults: Vec<(u32, &'a [Node])>,
    out: Rendered,
    /// Only indentation was written on this line so far.
    line_start: bool,
    depth: usize,
}

impl<'a> Renderer<'a> {
    fn nodes(&mut self, nodes: &'a [Node], parent: Option<usize>) {
        for n in nodes {
            match n {
                Node::Text(t) => self.text(t),
                Node::Stop {
                    number,
                    inner,
                    choices,
                } => {
                    let index = self.out.stops.len();
                    let start = self.out.text.len();
                    self.out.stops.push(Stop {
                        number: *number,
                        start,
                        end: start,
                        parent,
                        choices: choices.clone(),
                    });
                    if !inner.is_empty() {
                        self.nodes(inner, Some(index));
                    } else if self.depth == 0 {
                        // repeats the text of the other one, not its places
                        let of = self.defaults.iter().find(|(n, _)| n == number);
                        if let Some((_, nodes)) = of.copied() {
                            self.depth += 1;
                            let stops = self.out.stops.len();
                            self.nodes(nodes, None);
                            self.out.stops.truncate(stops);
                            self.depth -= 1;
                        }
                    }
                    self.out.stops[index].end = self.out.text.len();
                }
                Node::Variable {
                    name,
                    inner,
                    source,
                } => match ((self.style.variable)(name), inner) {
                    (Some(v), None) => self.value(&v),
                    (Some(v), _) if !v.is_empty() => self.value(&v),
                    (_, Some(inner)) => self.nodes(inner, parent),
                    (None, None) => self.text(source),
                },
            }
        }
    }

    fn text(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => {
                    self.out.text.push_str(self.style.eol);
                    self.out.text.push_str(self.style.indent);
                    self.line_start = true;
                }
                '\t' if self.line_start || self.out.text.is_empty() => {
                    self.line_start = true;
                    self.out.text.push_str(self.style.tab);
                }
                _ => {
                    self.line_start = false;
                    self.out.text.push(c);
                }
            }
        }
    }

    /// The value of a variable: as it is, but for its line ends.
    fn value(&mut self, text: &str) {
        self.line_start &= text.is_empty();
        let text = text.replace("\r\n", "\n").replace('\n', self.style.eol);
        self.out.text.push_str(&text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with its stops as `<number text>`.
    fn shown(body: &str, style: &Style) -> String {
        let r = Template::parse(body).render(style);
        let mut out = String::new();
        for (i, c) in r.text.char_indices().chain([(r.text.len(), '\0')]) {
            let ends = r.stops.iter().filter(|s| s.end == i && s.start < i);
            out.push_str(&">".repeat(ends.count()));
            for s in r.stops.iter().filter(|s| s.start == i) {
                out.push_str(&format!("<{} ", s.number));
                if s.end == i {
                    out.push('>');
                }
            }
            if c != '\0' {
                out.push(c);
            }
        }
        out
    }

    fn plain(body: &str) -> String {
        shown(body, &Style::default())
    }

    #[test]
    fn places() {
        assert_eq!(plain("fn ${1:name}($2) {$0}"), "fn <1 name>(<2 >) {<0 >}");
        assert_eq!(plain("${1:a ${2:b} c}"), "<1 a <2 b> c>");
        assert_eq!(plain("${1|one,t\\,wo|}!"), "<1 one>!");
        // the same number repeats the text, also before it
        assert_eq!(plain("$1 = ${1:x}; $1"), "<1 x> = <1 x>; <1 x>");
        assert_eq!(plain("${1:a$1}"), "<1 a<1 a>>");
        assert_eq!(plain("${1/(.*)/${1:/upcase}/g}."), "<1 >.");
        let r = Template::parse("${2:x}$0${1|a,b|}").render(&Style::default());
        assert_eq!(r.first(), Some(1));
        assert_eq!(r.stops[2].choices, ["a", "b"]);
        assert_eq!(
            Template::parse("x$0").render(&Style::default()).first(),
            Some(0)
        );
    }

    #[test]
    fn what_is_only_text() {
        for t in [
            "",
            "plain",
            "a } b",
            "$",
            "5 $ and $-",
            "${",
            "${1",
            "${1:x",
            "${x y}",
        ] {
            assert_eq!(plain(t), t, "{t}");
        }
        assert_eq!(plain(r"cost \$5 \} \\ \n"), r"cost $5 } \ \n");
        // names nobody knows
        assert_eq!(plain("$this->${HOME}"), "$this->${HOME}");
        let deep = "${1:".repeat(100) + &"}".repeat(100);
        plain(&deep);
        assert_eq!(plain(&"${1:".repeat(100)), "${1:".repeat(100));
    }

    #[test]
    fn variables() {
        let style = Style {
            variable: &|n| match n {
                "FILE" => Some("a\r\nb".into()),
                "NONE" => Some(String::new()),
                _ => None,
            },
            eol: "\n",
            ..Default::default()
        };
        assert_eq!(shown("$FILE.", &style), "a\nb.");
        assert_eq!(shown("${NONE:${1:x}}|$NONE|", &style), "<1 x>||");
        assert_eq!(shown("${OTHER:y}", &style), "y");
        assert_eq!(shown("${1:$FILE}", &style), "<1 a\nb>");
    }

    #[test]
    fn indentation() {
        let style = Style {
            eol: "\r\n",
            indent: "  ",
            tab: "    ",
            ..Default::default()
        };
        assert_eq!(
            shown("if $1 {\n\t\t${2:a}\tb\n}", &style),
            "if <1 > {\r\n          <2 a>\tb\r\n  }"
        );
    }
}
