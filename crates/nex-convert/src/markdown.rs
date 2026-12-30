//! Reads Markdown: CommonMark with the tables, task lists, footnotes, alerts,
//! math and definition lists of the Markdown Preview, `[[wiki links]]` and
//! the YAML at the top.
//!
//! The Markdown goes through HTML ([`crate::html`]), because it may have HTML
//! in it: a `<table>`, a centred `<div>` around Markdown, `<br>`, `<sub>`.

use crate::{Document, Meta};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Tags that hide the rest of a document until they are closed.
const SWALLOW: &[&str] = &[
    "script",
    "style",
    "title",
    "textarea",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "template",
    "plaintext",
    "select",
    "svg",
    "math",
];

fn safe_html(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let open = SWALLOW.iter().any(|t| {
        let count = |s: &str| {
            lower
                .match_indices(s)
                .filter(|(i, _)| {
                    lower[i + s.len()..]
                        .chars()
                        .next()
                        .is_none_or(|c| !c.is_ascii_alphanumeric())
                })
                .count()
        };
        count(&format!("<{t}")) > count(&format!("</{t}"))
    });
    if open {
        crate::esc(html)
    } else {
        html.to_string()
    }
}

/// What the address of a `[[wiki link]]` starts with in the documents of
/// [`read_notes`]; the note's name follows, percent-encoded.
pub const WIKI: &str = "nex-wiki:";

pub fn read(text: &str) -> Document {
    read_with(text, false, None)
}

/// What a program makes of the events of a document, with where in the text
/// they are, before it is read.
pub type Change<'a> =
    &'a dyn for<'e> Fn(Vec<(Event<'e>, Range<usize>)>) -> Vec<(Event<'e>, Range<usize>)>;

/// Like [`read`], with what `change` makes of its events. The title of a
/// callout (`> [!tip] Title`) ends with its line.
pub fn read_events(text: &str, change: Change) -> Document {
    read_with(text, false, Some(change))
}

/// Like [`read`], for a program that knows the other notes: `[[links]]` and
/// `![[pictures]]` stay, with addresses that start with [`WIKI`].
pub fn read_notes(text: &str) -> Document {
    read_with(text, true, None)
}

fn wiki_url(name: &str) -> String {
    // (in a table the `|` after a name is written `\|`)
    let name = name.strip_suffix('\\').unwrap_or(name);
    let mut url = WIKI.to_string();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

fn read_with(text: &str, notes: bool, change: Option<Change>) -> Document {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let text = text.replace("\r\n", "\n");
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let (text, _) = crate::tasks::with_markers(text);
    let mut yaml: Option<String> = None;
    let mut in_yaml = false;
    let mut wiki = false;
    let mut block: Option<String> = None;
    let mut events = Vec::new();
    // the first line of a quote: `[!tip] Title` ends with its line
    let mut quote: Option<String> = None;
    let parser = Parser::new_ext(&text, options);
    let read: Vec<Event> = match change {
        Some(change) => {
            let read = change(parser.into_offset_iter().collect());
            read.into_iter().map(|e| e.0).collect()
        }
        None => parser.collect(),
    };
    for e in read {
        if notes || change.is_some() {
            match (&e, &mut quote) {
                (Event::Start(Tag::BlockQuote(None)), _) => quote = Some(String::new()),
                (Event::Start(Tag::Paragraph), Some(_)) => {}
                (Event::Text(t), Some(line)) => line.push_str(t),
                (Event::SoftBreak, Some(line)) => {
                    let titled = line.starts_with("[!");
                    quote = None;
                    if titled {
                        events.push(Event::HardBreak);
                        continue;
                    }
                }
                (Event::Start(_) | Event::End(_), Some(line)) if line.is_empty() => quote = None,
                (Event::End(TagEnd::Paragraph), _) => quote = None,
                _ => {}
            }
        }
        match e {
            Event::Start(Tag::MetadataBlock(_)) => {
                in_yaml = yaml.is_none();
                yaml.get_or_insert_default();
            }
            Event::End(TagEnd::MetadataBlock(_)) => in_yaml = false,
            Event::Text(t) if in_yaml => yaml.get_or_insert_default().push_str(&t),
            Event::Start(Tag::Link {
                link_type: link_type @ LinkType::WikiLink { .. },
                dest_url,
                title,
                id,
            }) if notes => events.push(Event::Start(Tag::Link {
                link_type,
                dest_url: wiki_url(&dest_url).into(),
                title,
                id,
            })),
            Event::Start(Tag::Image {
                link_type: link_type @ LinkType::WikiLink { .. },
                dest_url,
                title,
                id,
            }) if notes => events.push(Event::Start(Tag::Image {
                link_type,
                dest_url: wiki_url(&dest_url).into(),
                title,
                id,
            })),
            // a note that is not in the exported file: its name stays
            Event::Start(Tag::Link {
                link_type: LinkType::WikiLink { .. },
                ..
            }) => wiki = true,
            Event::End(TagEnd::Link) if wiki => wiki = false,
            Event::Start(Tag::HtmlBlock) => block = Some(String::new()),
            Event::End(TagEnd::HtmlBlock) => {
                let html = block.take().unwrap_or_default();
                events.push(Event::Html(safe_html(&html).into()));
            }
            Event::Html(h) => match &mut block {
                Some(b) => b.push_str(&h),
                None => events.push(Event::Html(safe_html(&h).into())),
            },
            Event::InlineHtml(h) => events.push(Event::InlineHtml(safe_html(&h).into())),
            e => events.push(e),
        }
    }
    let mut html = String::with_capacity(text.len() * 3 / 2);
    pulldown_cmark::html::push_html(&mut html, events.into_iter());
    let mut doc = crate::html::read_markdown(&html);
    doc.meta = yaml.as_deref().map(front_matter).unwrap_or_default();
    doc.name_headings();
    doc
}

/// The title, authors and the like of the YAML at the top.
pub fn front_matter(yaml: &str) -> Meta {
    fn unquote(s: &str) -> String {
        let s = s.trim();
        for q in ['"', '\''] {
            if let Some(inner) = s.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
                return if q == '"' {
                    inner.replace("\\\"", "\"").replace("\\\\", "\\")
                } else {
                    inner.replace("''", "'")
                };
            }
        }
        s.to_string()
    }
    let mut fields: Vec<(String, Vec<String>)> = Vec::new();
    for line in yaml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some((_, values)) = fields.last_mut() {
                values.push(unquote(item));
            }
            continue;
        }
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let values = match value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            Some(list) => list.split(',').map(unquote).collect(),
            None if value.is_empty() => Vec::new(),
            None => vec![unquote(value)],
        };
        fields.push((key.trim().to_ascii_lowercase(), values));
    }
    let get = |names: &[&str]| -> Vec<String> {
        fields
            .iter()
            .find(|(k, _)| names.contains(&k.as_str()))
            .map(|(_, v)| v.iter().filter(|v| !v.is_empty()).cloned().collect())
            .unwrap_or_default()
    };
    let first = |names: &[&str]| get(names).into_iter().next();
    Meta {
        title: first(&["title"]),
        authors: get(&["author", "authors", "creator"]),
        date: first(&["date", "created"]),
        language: first(&["lang", "language"]),
        description: first(&["description", "summary"]),
        cover: first(&["cover", "cover-image"]),
    }
}
