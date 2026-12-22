//! The tree, and [`Data`], the plain values it stands for.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Json,
    Yaml,
    Toml,
    Xml,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Json, Format::Yaml, Format::Toml, Format::Xml];

    pub fn name(self) -> &'static str {
        match self {
            Format::Json => "JSON",
            Format::Yaml => "YAML",
            Format::Toml => "TOML",
            Format::Xml => "XML",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Yaml => "yaml",
            Format::Toml => "toml",
            Format::Xml => "xml",
        }
    }
}

pub type Id = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
    /// A date or time of TOML.
    Date,
    /// `*name` of YAML: `Node::target` is what it stands for.
    Alias,
    /// Several documents in one file: YAML's `---`, JSON Lines.
    Stream,
    /// The document node of XML, above its root element.
    Document,
    Element,
    Attribute,
    Text,
    CData,
    Comment,
    /// `<?name …?>`, and the XML declaration.
    Instruction,
    /// `<!DOCTYPE …>`
    Doctype,
}

impl Kind {
    pub fn is_scalar(self) -> bool {
        matches!(
            self,
            Kind::String | Kind::Number | Kind::Bool | Kind::Null | Kind::Date
        )
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    pub parent: Option<Id>,
    pub children: Vec<Id>,
    /// The key in an object; the name of an element, attribute or
    /// instruction.
    pub key: Option<String>,
    /// Where the key is written: twice for an element with a closing tag,
    /// once per mention for a table of TOML.
    pub keys: Vec<Range<usize>>,
    /// The value of a scalar, unescaped; the text of a text node or
    /// comment; the name of an alias.
    pub value: String,
    /// The value in the text, quotes included (but not those of an XML
    /// attribute). For an element, what is between its tags.
    pub span: Range<usize>,
    /// The whole entry: key and value, or the element with its tags.
    pub entry: Range<usize>,
    /// Brackets around its children (JSON, and YAML's and TOML's inline
    /// collections) rather than lines.
    pub flow: bool,
    /// `<name/>`
    pub self_closing: bool,
    /// White space between elements, not worth showing.
    pub blank: bool,
    /// An alias' node.
    pub target: Option<Id>,
    /// The anchor and tag of a YAML node, as written.
    pub props: Range<usize>,
}

impl Node {
    pub fn new(kind: Kind, span: Range<usize>) -> Node {
        Node {
            kind,
            parent: None,
            children: Vec::new(),
            key: None,
            keys: Vec::new(),
            value: String::new(),
            entry: span.clone(),
            span,
            flow: false,
            self_closing: false,
            blank: false,
            target: None,
            props: 0..0,
        }
    }
}

/// `[table]` or `[[table]]` of TOML, up to the next one. The first section
/// is what comes before any header.
#[derive(Debug, Clone)]
pub struct Section {
    pub node: Id,
    pub header: Range<usize>,
    /// From the start of the header's line to the next header's line.
    pub range: Range<usize>,
    pub array: bool,
    pub path: Vec<String>,
}

/// `key = value` of TOML.
#[derive(Debug, Clone)]
pub struct Statement {
    pub section: usize,
    /// The node of the value.
    pub node: Id,
    pub range: Range<usize>,
    /// The key as written, dots included.
    pub key: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct Tree {
    pub format: Format,
    pub nodes: Vec<Node>,
    pub root: Id,
    /// The comments, in order (not XML's, which are nodes).
    pub comments: Vec<Range<usize>>,
    pub sections: Vec<Section>,
    pub statements: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    /// Byte offset into the text.
    pub offset: usize,
}

impl ParseError {
    pub fn new(message: impl Into<String>, offset: usize) -> ParseError {
        ParseError {
            message: message.into(),
            offset,
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Tree {
    pub fn new(format: Format) -> Tree {
        Tree {
            format,
            nodes: Vec::new(),
            root: 0,
            comments: Vec::new(),
            sections: Vec::new(),
            statements: Vec::new(),
        }
    }

    pub fn node(&self, id: Id) -> &Node {
        &self.nodes[id]
    }

    pub(crate) fn add(&mut self, parent: Option<Id>, mut node: Node) -> Id {
        let id = self.nodes.len();
        node.parent = parent;
        self.nodes.push(node);
        if let Some(p) = parent {
            self.nodes[p].children.push(id);
        }
        id
    }

    /// The node an alias stands for, else the node itself.
    pub fn resolve(&self, id: Id) -> Id {
        let mut at = id;
        // an alias never names another one, but a loop would hang here
        for _ in 0..8 {
            match self.nodes[at].target {
                Some(t) if self.nodes[at].kind == Kind::Alias => at = t,
                _ => break,
            }
        }
        at
    }

    pub fn index_in_parent(&self, id: Id) -> Option<usize> {
        let p = self.nodes[id].parent?;
        self.nodes[p].children.iter().position(|c| *c == id)
    }

    /// From the root's child down to `id`: the position of each node among
    /// its siblings.
    pub fn positions(&self, id: Id) -> Vec<usize> {
        let mut out = Vec::new();
        let mut at = id;
        while let (Some(i), Some(p)) = (self.index_in_parent(at), self.nodes[at].parent) {
            out.push(i);
            at = p;
        }
        out.reverse();
        out
    }

    pub fn at_positions(&self, positions: &[usize]) -> Option<Id> {
        let mut at = self.root;
        for i in positions {
            at = *self.nodes[at].children.get(*i)?;
        }
        Some(at)
    }

    /// The innermost node at byte `offset` of the text.
    pub fn node_at(&self, offset: usize) -> Id {
        if self.format == Format::Toml {
            if let Some(id) = self.toml_at(offset) {
                return id;
            }
            return self.root;
        }
        let mut at = self.root;
        loop {
            let children = &self.nodes[at].children;
            // the children are in the order of the text
            let i = children.partition_point(|c| self.nodes[*c].entry.end < offset);
            // between two that touch, the one that starts here
            let hit = children[i..].iter().take(2).copied().rev().find(|c| {
                let n = &self.nodes[*c];
                n.entry.start <= offset && offset <= n.entry.end && !n.blank
            });
            match hit {
                Some(c) => at = c,
                None => return at,
            }
        }
    }

    fn toml_at(&self, offset: usize) -> Option<Id> {
        let i = self.statements.partition_point(|s| s.range.end < offset);
        if let Some(s) = self.statements.get(i) {
            if s.range.start <= offset {
                let mut at = s.node;
                'down: loop {
                    for c in &self.nodes[at].children {
                        let e = &self.nodes[*c].entry;
                        if e.start <= offset && offset <= e.end {
                            at = *c;
                            continue 'down;
                        }
                    }
                    return Some(at);
                }
            }
        }
        let i = self
            .sections
            .partition_point(|s| s.range.start <= offset)
            .checked_sub(1)?;
        Some(self.sections[i].node)
    }

    /// Whether `id` is `above` or inside it.
    pub fn is_within(&self, id: Id, above: Id) -> bool {
        let mut at = Some(id);
        while let Some(i) = at {
            if i == above {
                return true;
            }
            at = self.nodes[i].parent;
        }
        false
    }

    /// Where the node starts in the text: what a click on it goes to.
    pub fn start(&self, id: Id) -> usize {
        self.nodes[id].entry.start
    }

    /// The JSONPath or XPath of a node.
    pub fn path(&self, id: Id) -> String {
        if self.format == Format::Xml {
            return self.xpath(id);
        }
        let mut steps = Vec::new();
        let mut at = id;
        while let Some(p) = self.nodes[at].parent {
            let node = &self.nodes[at];
            match &node.key {
                Some(k) if is_plain_name(k) => steps.push(format!(".{k}")),
                Some(k) => steps.push(format!("[{}]", quote_path(k))),
                None => steps.push(format!("[{}]", self.index_in_parent(at).unwrap_or(0))),
            }
            at = p;
        }
        steps.push("$".into());
        steps.reverse();
        steps.concat()
    }

    fn xpath(&self, id: Id) -> String {
        let mut steps = Vec::new();
        let mut at = id;
        while let Some(p) = self.nodes[at].parent {
            let node = &self.nodes[at];
            let name = node.key.clone().unwrap_or_default();
            let test = match node.kind {
                Kind::Attribute => {
                    steps.push(format!("/@{name}"));
                    at = p;
                    continue;
                }
                Kind::Element => name,
                Kind::Comment => "comment()".into(),
                Kind::Instruction => "processing-instruction()".into(),
                _ => "text()".into(),
            };
            let same = |k: Kind| match k {
                Kind::CData => Kind::Text,
                k => k,
            };
            let alike: Vec<Id> = self.nodes[p]
                .children
                .iter()
                .copied()
                .filter(|c| {
                    let n = &self.nodes[*c];
                    same(n.kind) == same(node.kind)
                        && (n.kind != Kind::Element || n.key == node.key)
                })
                .collect();
            let i = alike.iter().position(|c| *c == at).unwrap_or(0);
            steps.push(if alike.len() > 1 {
                format!("/{test}[{}]", i + 1)
            } else {
                format!("/{test}")
            });
            at = p;
        }
        steps.reverse();
        if steps.is_empty() {
            "/".into()
        } else {
            steps.concat()
        }
    }

    /// All the text in an element: XPath's string value.
    pub fn text_of(&self, id: Id) -> String {
        let n = &self.nodes[id];
        match n.kind {
            Kind::Element | Kind::Document => {
                let mut out = String::new();
                self.collect_text(id, &mut out);
                out
            }
            _ => n.value.clone(),
        }
    }

    fn collect_text(&self, id: Id, out: &mut String) {
        for c in &self.nodes[id].children {
            match self.nodes[*c].kind {
                Kind::Text | Kind::CData => out.push_str(&self.nodes[*c].value),
                Kind::Element => self.collect_text(*c, out),
                _ => {}
            }
        }
    }

    /// The nodes in the order of the tree, `id` first.
    pub fn descendants(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            out.push(i);
            stack.extend(self.nodes[i].children.iter().rev());
        }
        out
    }

    /// The plain value of a node.
    pub fn data(&self, id: Id) -> Result<Data, String> {
        // aliases of aliased collections grow exponentially ("billion
        // laughs"): stop at a size no real file has
        let mut budget = self.nodes.len().saturating_mul(20).max(100_000);
        self.data_of(id, 0, &mut budget)
    }

    fn data_of(&self, id: Id, depth: usize, budget: &mut usize) -> Result<Data, String> {
        if depth > crate::MAX_DEPTH {
            return Err("The document is nested too deeply".into());
        }
        *budget = budget
            .checked_sub(1)
            .ok_or("The aliases of the document expand to too much")?;
        let id = self.resolve(id);
        let n = &self.nodes[id];
        Ok(match n.kind {
            Kind::Object => {
                let mut out: Vec<(String, Data)> = Vec::with_capacity(n.children.len());
                let mut merged: Vec<(String, Data)> = Vec::new();
                for c in &n.children {
                    let key = self.nodes[*c].key.clone().unwrap_or_default();
                    let v = self.data_of(*c, depth + 1, budget)?;
                    if key == "<<" && self.format == Format::Yaml {
                        match v {
                            Data::Object(m) => merged.extend(m),
                            Data::Array(a) => {
                                for m in a {
                                    if let Data::Object(m) = m {
                                        merged.extend(m);
                                    }
                                }
                            }
                            v => out.push((key, v)),
                        }
                    } else {
                        out.push((key, v));
                    }
                }
                if !merged.is_empty() {
                    // keys of the mapping itself win, then the first merged
                    let mut seen: std::collections::HashSet<String> =
                        out.iter().map(|(k, _)| k.clone()).collect();
                    for (k, v) in merged {
                        if seen.insert(k.clone()) {
                            out.push((k, v));
                        }
                    }
                }
                Data::Object(out)
            }
            Kind::Array | Kind::Stream => Data::Array(
                n.children
                    .iter()
                    .map(|c| self.data_of(*c, depth + 1, budget))
                    .collect::<Result<_, _>>()?,
            ),
            Kind::Number => Data::Number(n.value.clone()),
            Kind::Bool => Data::Bool(n.value == "true"),
            Kind::Null => Data::Null,
            Kind::Date => Data::Date(n.value.clone()),
            Kind::Document | Kind::Element => crate::xml::to_data(self, id, depth, budget)?,
            _ => Data::String(n.value.clone()),
        })
    }

    pub(crate) fn data_with(
        &self,
        id: Id,
        depth: usize,
        budget: &mut usize,
    ) -> Result<Data, String> {
        self.data_of(id, depth, budget)
    }
}

/// Whether a key can follow a dot in a JSONPath.
pub(crate) fn is_plain_name(k: &str) -> bool {
    let mut c = k.chars();
    c.next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic() || !c.is_ascii())
        && c.all(|c| c == '_' || c.is_ascii_alphanumeric() || !c.is_ascii())
}

fn quote_path(k: &str) -> String {
    let mut out = String::from("'");
    for c in k.chars() {
        match c {
            '\'' => out.push_str("\\'"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// A plain value, as every format can hold it. Numbers keep their digits.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Date(String),
    Array(Vec<Data>),
    Object(Vec<(String, Data)>),
}

impl Data {
    /// What typed text stands for: `true`, `null`, a number, `[]`, `{}`, a
    /// quoted text, else the text itself.
    pub fn from_typed(text: &str) -> Data {
        match text.trim() {
            "null" => Data::Null,
            "true" => Data::Bool(true),
            "false" => Data::Bool(false),
            "[]" => Data::Array(Vec::new()),
            "{}" => Data::Object(Vec::new()),
            t if crate::json::is_number(t) => Data::Number(t.into()),
            t if t.len() > 1 && t.starts_with('"') && t.ends_with('"') => {
                match serde_json::from_str::<String>(t) {
                    Ok(s) => Data::String(s),
                    Err(_) => Data::String(text.into()),
                }
            }
            _ => Data::String(text.into()),
        }
    }

    pub fn is_container(&self) -> bool {
        matches!(self, Data::Array(_) | Data::Object(_))
    }
}
