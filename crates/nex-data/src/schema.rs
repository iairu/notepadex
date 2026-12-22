//! Checks JSON, YAML and TOML against a JSON Schema (drafts 4 to 2020-12),
//! each problem with the node it is about.

use crate::tree::*;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub node: Id,
    pub message: String,
}

/// Fetches a schema another one refers to.
pub type Fetch = std::sync::Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

struct Fetcher(Fetch);

impl jsonschema::Retrieve for Fetcher {
    fn retrieve(
        &self,
        uri: &jsonschema::Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let text = (self.0)(uri.as_str())?;
        Ok(to_json(&text)?)
    }
}

/// A schema written in JSON (comments allowed) or YAML.
fn to_json(text: &str) -> Result<Value, String> {
    if let Ok(v) = serde_json::from_str(text) {
        return Ok(v);
    }
    let json = crate::parse(text, Format::Json);
    let tree = match json {
        Ok(t) => t,
        Err(e) => crate::parse(text, Format::Yaml).map_err(|_| e.message)?,
    };
    value(&tree.data(tree.root)?)
}

fn value(data: &Data) -> Result<Value, String> {
    Ok(match data {
        Data::Null => Value::Null,
        Data::Bool(b) => Value::Bool(*b),
        Data::Number(n) => match crate::json::plain_number(n) {
            Some(n) => serde_json::from_str(&n).map_err(|_| format!("{n} is too large"))?,
            None => Value::String(n.clone()),
        },
        Data::String(s) | Data::Date(s) => Value::String(s.clone()),
        Data::Array(a) => Value::Array(a.iter().map(value).collect::<Result<_, _>>()?),
        Data::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| Ok((k.clone(), value(v)?)))
                .collect::<Result<_, String>>()?,
        ),
    })
}

/// The problems of the document, at most `max`. `base` is where the schema
/// is from, for what it refers to.
pub fn check(
    tree: &Tree,
    schema: &str,
    base: Option<&str>,
    fetch: Fetch,
    max: usize,
) -> Result<Vec<Problem>, String> {
    let schema = to_json(schema).map_err(|e| format!("The schema can't be read: {e}"))?;
    let mut options = jsonschema::options()
        .with_retriever(Fetcher(fetch))
        .should_validate_formats(true);
    if let Some(b) = base {
        options = options.with_base_uri(b);
    }
    let validator = options
        .build(&schema)
        .map_err(|e| format!("The schema can't be used: {e}"))?;
    // of several documents, each on its own
    let roots = match tree.node(tree.root).kind {
        Kind::Stream => tree.node(tree.root).children.clone(),
        _ => vec![tree.root],
    };
    let mut out = Vec::new();
    for root in roots {
        let mut data = tree.data(root)?;
        // the key that names the schema is not part of the document
        if let (Data::Object(o), Some(p)) = (&mut data, schema.get("properties")) {
            if p.get("$schema").is_none() {
                o.retain(|(k, _)| k != "$schema");
            }
        }
        let instance = value(&data)?;
        for e in validator.iter_errors(&instance) {
            if out.len() >= max {
                return Ok(out);
            }
            let node = at_pointer(tree, root, e.instance_path().as_str());
            let mut message = e.to_string();
            if message.chars().count() > 300 {
                message = message.chars().take(300).collect::<String>() + "…";
            }
            out.push(Problem { node, message });
        }
    }
    out.sort_by_key(|p| tree.start(p.node));
    Ok(out)
}

/// The node a JSON pointer names, as far as there is one (a merged key of
/// YAML is not at its place).
fn at_pointer(tree: &Tree, root: Id, pointer: &str) -> Id {
    let mut at = root;
    for part in pointer.split('/').skip(1) {
        let part = part.replace("~1", "/").replace("~0", "~");
        let n = tree.node(tree.resolve(at));
        let next = if n.kind == Kind::Array {
            part.parse::<usize>()
                .ok()
                .and_then(|i| n.children.get(i).copied())
        } else {
            n.children
                .iter()
                .copied()
                .find(|c| tree.node(*c).key.as_deref() == Some(&part))
        };
        match next {
            Some(n) => at = n,
            None => break,
        }
    }
    at
}

/// The schema a document names itself: `"$schema"`, or a comment
/// `yaml-language-server: $schema=…` (YAML) or `:schema …` (TOML).
pub fn named(text: &str, tree: &Tree) -> Option<String> {
    let mut root = tree.node(tree.root);
    if root.kind == Kind::Stream {
        root = tree.node(*root.children.first()?);
    }
    for c in tree.comments.iter().take(20) {
        let t = text[c.clone()].trim_start_matches('#').trim();
        let url = t
            .strip_prefix("yaml-language-server:")
            .and_then(|r| r.trim().strip_prefix("$schema="))
            .or_else(|| t.strip_prefix(":schema "));
        if let Some(u) = url {
            return u.split_whitespace().next().map(str::to_string);
        }
    }
    root.children
        .iter()
        .map(|c| tree.node(*c))
        .find(|n| n.key.as_deref() == Some("$schema") && n.kind == Kind::String)
        .map(|n| n.value.clone())
        .filter(|s| !s.is_empty())
}
