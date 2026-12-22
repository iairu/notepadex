//! A small tree of elements, read from HTML (as browsers read it) or XML.
//! Names have no namespace prefix; attributes keep theirs without the colon
//! part in XML (`w:val` is `val`), except that `r:id` stays `r:id`.

use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

/// Elements nested deeper than this are read as their text.
const MAX_DEPTH: usize = 200;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    El(El),
    Text(String),
}

impl El {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.attr("class")
            .is_some_and(|c| c.split_ascii_whitespace().any(|c| c == class))
    }

    /// The child elements.
    pub fn els(&self) -> impl Iterator<Item = &El> {
        self.children.iter().filter_map(|n| match n {
            Node::El(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// The first child element named `name`.
    pub fn child(&self, name: &str) -> Option<&El> {
        self.els().find(|e| e.name == name)
    }

    /// The first element named `name` in the tree below.
    pub fn find(&self, name: &str) -> Option<&El> {
        self.els().find_map(|e| {
            if e.name == name {
                Some(e)
            } else {
                e.find(name)
            }
        })
    }

    /// Calls `f` for every element below, in document order.
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a El)) {
        for e in self.els() {
            f(e);
            e.walk(f);
        }
    }

    pub fn text(&self) -> String {
        fn add(e: &El, out: &mut String) {
            for n in &e.children {
                match n {
                    Node::Text(t) => out.push_str(t),
                    Node::El(e) => add(e, out),
                }
            }
        }
        let mut out = String::new();
        add(self, &mut out);
        out
    }
}

fn html_text(node: &Handle) -> String {
    let mut out = String::new();
    let mut stack = vec![node.clone()];
    while let Some(n) = stack.pop() {
        if let NodeData::Text { contents } = &n.data {
            out.push_str(&contents.borrow());
        }
        stack.extend(n.children.borrow().iter().rev().cloned());
    }
    out
}

fn html_children(node: &Handle, depth: usize) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for c in node.children.borrow().iter() {
        match &c.data {
            NodeData::Text { contents } => out.push(Node::Text(contents.borrow().to_string())),
            NodeData::Element { name, attrs, .. } => {
                let local: &str = &name.local;
                // <m:math>
                let local = local.rsplit(':').next().unwrap_or(local);
                let children = if depth >= MAX_DEPTH {
                    vec![Node::Text(html_text(c))]
                } else {
                    html_children(c, depth + 1)
                };
                out.push(Node::El(El {
                    name: local.to_string(),
                    attrs: attrs
                        .borrow()
                        .iter()
                        .map(|a| (a.name.local.to_string(), a.value.to_string()))
                        .collect(),
                    children,
                }));
            }
            _ => {}
        }
    }
    out
}

/// Reads an HTML document or a piece of one; the root is the document.
pub fn from_html(html: &str) -> El {
    let dom = html5ever::parse_document(RcDom::default(), Default::default()).one(html);
    El {
        name: String::new(),
        attrs: Vec::new(),
        children: html_children(&dom.document, 0),
    }
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// XHTML as HTML: `<a id="x"/>` and `<title/>` are whole elements there,
/// and open tags in HTML.
pub fn from_xhtml(text: &str) -> El {
    let mut out = String::with_capacity(text.len() + 64);
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        rest = &rest[lt..];
        if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            let end = cdata.find("]]>").unwrap_or(cdata.len());
            out.push_str(&crate::esc(&cdata[..end]));
            rest = cdata.get(end + 3..).unwrap_or("");
            continue;
        }
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(rest.len(), |e| e + 3);
            rest = &rest[end..];
            continue;
        }
        // the tag's end: the first > outside quotes
        let mut quote = None;
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            match (quote, c) {
                (None, '"' | '\'') => quote = Some(c),
                (Some(q), c) if c == q => quote = None,
                (None, '>') => {
                    end = i + 1;
                    break;
                }
                _ => {}
            }
        }
        let tag = &rest[..end];
        rest = &rest[end..];
        let name: String = tag[1..]
            .chars()
            .take_while(|c| !c.is_whitespace() && !matches!(c, '/' | '>'))
            .collect();
        if tag.starts_with("<?") {
            continue;
        }
        match tag.strip_suffix("/>") {
            Some(open) if !name.is_empty() && !VOID.contains(&name.as_str()) => {
                out.push_str(open);
                out.push_str("></");
                out.push_str(&name);
                out.push('>');
            }
            _ => out.push_str(tag),
        }
    }
    out.push_str(rest);
    from_html(&out)
}

/// Reads XML.
pub fn from_xml(xml: &str) -> Result<El, String> {
    fn conv(n: roxmltree::Node, depth: usize) -> El {
        let mut e = El {
            name: n.tag_name().name().to_string(),
            attrs: n
                .attributes()
                .map(|a| {
                    // r:id, r:embed: a relationship; w:id and the rest
                    let rel = a
                        .namespace()
                        .is_some_and(|ns| ns.ends_with("/relationships"));
                    let name = if rel {
                        format!("r:{}", a.name())
                    } else {
                        a.name().to_string()
                    };
                    (name, a.value().to_string())
                })
                .collect(),
            children: Vec::new(),
        };
        for c in n.children() {
            if c.is_text() {
                e.children
                    .push(Node::Text(c.text().unwrap_or("").to_string()));
            } else if c.is_element() && depth < MAX_DEPTH {
                e.children.push(Node::El(conv(c, depth + 1)));
            }
        }
        e
    }
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, options).map_err(|e| e.to_string())?;
    Ok(conv(doc.root_element(), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xhtml_empty_elements_are_closed() {
        let d = from_xhtml(
            "<?xml version='1.0'?><html><head><title/></head><body><a id=\"x\"/><p title='a>b'>T&nbsp;x<br/>y</p></body></html>",
        );
        let body = d.find("body").unwrap();
        assert_eq!(body.text(), "T\u{a0}xy");
        assert_eq!(body.els().count(), 2);
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let html = format!("{}x{}", "<div>".repeat(3_000), "</div>".repeat(3_000));
        assert_eq!(from_html(&html).text(), "x");
    }
}
