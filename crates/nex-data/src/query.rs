//! Finds nodes: JSONPath in JSON, YAML and TOML, XPath in XML.

use crate::tree::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    Nodes(Vec<Id>),
    /// What an XPath expression like `count(//a)` comes to.
    Value(String),
}

/// The name of the query language of a format.
pub fn language(format: Format) -> &'static str {
    match format {
        Format::Xml => "XPath",
        _ => "JSONPath",
    }
}

pub fn run(tree: &Tree, query: &str) -> Result<Found, String> {
    let query = query.trim();
    if tree.format == Format::Xml {
        return crate::xpath::run(tree, query);
    }
    // `.a.b` and `a.b` are short for `$.a.b`
    let full = match query.chars().next() {
        None => return Err("The query is empty".into()),
        Some('$') => query.to_string(),
        Some('.' | '[') => format!("${query}"),
        Some(_) => format!("$.{query}"),
    };
    crate::jsonpath::run(tree, &full).map(Found::Nodes)
}
