//! A small XML tree that keeps the order of what is in it.

/// Far more than a diagram has. [`Node`] calls itself for each level, and so
/// does all that reads one.
const MAX_DEPTH: usize = 200;

/// Parses XML that is going to be made into [`Node`]s.
pub fn parse(text: &str) -> Result<roxmltree::Document<'_>, String> {
    let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
    let mut node = doc.root();
    let mut depth = 0;
    loop {
        if let Some(kid) = node.first_child() {
            node = kid;
            depth += 1;
            if depth > MAX_DEPTH {
                return Err("the XML is nested too deeply".into());
            }
            continue;
        }
        // the next one beside it, or beside what it is in
        node = loop {
            if let Some(next) = node.next_sibling() {
                break next;
            }
            match node.parent() {
                Some(up) => node = up,
                None => return Ok(doc),
            }
            depth -= 1;
        };
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn new(name: &str) -> Node {
        Node {
            name: name.into(),
            ..Default::default()
        }
    }

    pub fn from(n: roxmltree::Node) -> Node {
        Node {
            name: n.tag_name().name().into(),
            attrs: n
                .attributes()
                .map(|a| (a.name().to_string(), a.value().to_string()))
                .collect(),
            kids: n
                .children()
                .filter(|c| c.is_element())
                .map(Node::from)
                .collect(),
            text: if n.children().any(|c| c.is_element()) {
                String::new()
            } else {
                n.text().unwrap_or("").into()
            },
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == key).map(|a| a.1.as_str())
    }

    pub fn num(&self, key: &str) -> Option<f64> {
        self.get(key)?
            .trim()
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.attrs.iter_mut().find(|a| a.0 == key) {
            Some(a) => a.1 = value,
            None => self.attrs.push((key.into(), value)),
        }
    }

    pub fn with(mut self, key: &str, value: impl Into<String>) -> Node {
        self.set(key, value);
        self
    }

    pub fn unset(&mut self, key: &str) {
        self.attrs.retain(|a| a.0 != key);
    }

    pub fn kid(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }

    pub fn kid_mut(&mut self, name: &str) -> &mut Node {
        let i = match self.kids.iter().position(|k| k.name == name) {
            Some(i) => i,
            None => {
                self.kids.push(Node::new(name));
                self.kids.len() - 1
            }
        };
        &mut self.kids[i]
    }

    /// `lead` is the line break and the spaces before the element, or
    /// nothing when it is all on one line.
    pub fn write(&self, out: &mut String, lead: &str) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            escape(v, out);
            out.push('"');
        }
        if self.kids.is_empty() && self.text.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        if self.kids.is_empty() {
            escape(&self.text, out);
        } else {
            let inner = if lead.is_empty() {
                String::new()
            } else {
                format!("{lead}  ")
            };
            for k in &self.kids {
                out.push_str(&inner);
                k.write(out, &inner);
            }
            out.push_str(lead);
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
}

pub fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xa;"),
            '\t' => out.push_str("&#x9;"),
            '\r' => out.push_str("&#xd;"),
            // not allowed in XML
            c if (c as u32) < 32 => {}
            c => out.push(c),
        }
    }
}
