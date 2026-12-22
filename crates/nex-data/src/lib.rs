//! JSON, YAML, TOML and XML as one tree whose nodes know their place in
//! the text, so that an edit of the tree changes only the text it is about:
//! comments, order, quotes and layout stay as they were.
//!
//! * [`parse`] reads a text into a [`Tree`].
//! * [`edit::apply`] edits it: every edit is read again and compared with
//!   what was asked for, and refused when the two differ.
//! * [`query`] finds nodes with JSONPath (RFC 9535) or XPath 1.0.
//! * [`layout`] formats and minifies, [`edit::sort`] sorts.
//! * [`convert`] turns one format into another.
//! * [`schema`] checks a document against a JSON Schema.

pub mod convert;
pub mod edit;
mod gaps;
mod json;
pub mod jsonpath;
pub mod layout;
pub mod query;
pub mod schema;
mod toml;
mod tree;
mod xml;
pub mod xpath;
mod yaml;

pub use tree::{Data, Format, Id, Kind, Node, ParseError, Section, Statement, Tree};

/// Containers nested deeper than this are refused: the readers and writers
/// are recursive, and a deeper file is an attack or a mistake.
pub const MAX_DEPTH: usize = 200;

pub fn parse(text: &str, format: Format) -> Result<Tree, ParseError> {
    match format {
        Format::Json => json::parse(text),
        Format::Yaml => yaml::parse(text),
        Format::Toml => toml::parse(text),
        Format::Xml => xml::parse(text),
    }
}
