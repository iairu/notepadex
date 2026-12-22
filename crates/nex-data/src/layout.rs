//! Format and minify: the same document, laid out anew. The result is read
//! again and compared, and refused if it says anything else.

use crate::tree::*;

fn checked(text: &str, tree: &Tree, new: String, comments: bool) -> Result<String, String> {
    let after = crate::parse(&new, tree.format)
        .map_err(|e| format!("The document can't be laid out: {e}"))?;
    let count = |t: &Tree| t.comments.len();
    let same = crate::edit::exact_hash(text, tree, comments)
        == crate::edit::exact_hash(&new, &after, comments);
    if !same || (comments && count(tree) != count(&after)) {
        return Err("The document can't be laid out without changing what it says".into());
    }
    Ok(new)
}

/// `unit` is one step of indentation (YAML takes no tabs: two spaces).
pub fn format(text: &str, tree: &Tree, unit: &str) -> Result<String, String> {
    let new = match tree.format {
        Format::Json => crate::json::format(text, tree, unit),
        Format::Yaml => crate::yaml::format(text, tree, unit)?,
        Format::Toml => crate::toml::format(text, tree),
        Format::Xml => crate::xml::format(text, tree, unit),
    };
    checked(text, tree, new, true)
}

/// Comments go too.
pub fn minify(text: &str, tree: &Tree) -> Result<String, String> {
    let new = match tree.format {
        Format::Json => crate::json::minify(text, tree),
        Format::Yaml => crate::yaml::minify(text, tree)?,
        Format::Toml => crate::toml::minify(text, tree),
        Format::Xml => crate::xml::minify(text, tree),
    };
    checked(text, tree, new, false)
}
