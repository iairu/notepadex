//! One format into another, by way of [`Data`].

use crate::tree::*;

/// The other format's text, and what it could not hold.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    pub text: String,
    pub notes: Vec<String>,
}

fn has(data: &Data, test: &dyn Fn(&Data) -> bool) -> bool {
    test(data)
        || match data {
            Data::Array(a) => a.iter().any(|v| has(v, test)),
            Data::Object(o) => o.iter().any(|(_, v)| has(v, test)),
            _ => false,
        }
}

/// Writes `data`; `unit` is one step of indentation.
pub fn write(data: &Data, to: Format, unit: &str) -> Converted {
    let mut notes = Vec::new();
    let eol = "\n";
    let text = match to {
        Format::Json => {
            let odd =
                |d: &Data| matches!(d, Data::Number(n) if crate::json::plain_number(n).is_none());
            if has(data, &odd) {
                notes.push("JSON has no infinity or NaN: they became texts".into());
            }
            let mut out = String::new();
            crate::json::write(data, unit, "", eol, &mut out);
            out + eol
        }
        Format::Yaml => crate::yaml::write_block(data, unit, "", eol) + eol,
        Format::Toml => {
            let mut lost = crate::toml::Lost::default();
            let mut out = String::new();
            match data {
                Data::Object(o) => crate::toml::write_table(o, "", eol, &mut out, &mut lost),
                other => {
                    let key = if matches!(other, Data::Array(_)) {
                        "items"
                    } else {
                        "value"
                    };
                    notes.push(format!(
                        "A TOML file is a table: the document is its \"{key}\""
                    ));
                    let o = [(key.to_string(), other.clone())];
                    crate::toml::write_table(&o, "", eol, &mut out, &mut lost);
                }
            }
            if lost.nulls > 0 {
                notes.push(format!("TOML has no null: {} left out", lost.nulls));
            }
            if lost.numbers > 0 {
                notes.push(format!(
                    "{} numbers too large for TOML became texts",
                    lost.numbers
                ));
            }
            out
        }
        Format::Xml => {
            let mut w = crate::xml::Writer {
                unit,
                eol,
                out: format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{eol}"),
                renamed: false,
            };
            match data {
                // one key is the root element
                Data::Object(o)
                    if o.len() == 1
                        && !matches!(o[0].1, Data::Array(_))
                        && !o[0].0.starts_with(['@', '#']) =>
                {
                    w.element(&o[0].0, &o[0].1, "");
                }
                _ => w.element("root", data, ""),
            }
            if w.renamed {
                notes.push("Keys that are no names in XML were changed".into());
            }
            // XML has no control characters but tab and line breaks
            let bad = |c: char| (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r');
            if w.out.contains(bad) {
                notes.push("Control characters, which XML can't hold, were left out".into());
                w.out.retain(|c| !bad(c));
            }
            w.out
        }
    };
    Converted { text, notes }
}

/// Converts a node (or the whole document: its root).
pub fn convert(tree: &Tree, id: Id, to: Format, unit: &str) -> Result<Converted, String> {
    let mut data = tree.data(id)?;
    // an element on its own keeps its name
    let n = tree.node(id);
    if n.kind == Kind::Element {
        data = Data::Object(vec![(n.key.clone().unwrap_or_default(), data)]);
    }
    let mut out = write(&data, to, unit);
    let comments = !tree.comments.is_empty() || tree.nodes.iter().any(|n| n.kind == Kind::Comment);
    if comments && id == tree.root {
        out.notes.push("Comments are not converted".into());
    }
    if n.kind == Kind::Stream {
        out.notes
            .push("The documents of the file became one list".into());
    }
    Ok(out)
}
