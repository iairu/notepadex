//! Colours for the code in notes.

use nex_convert::esc;
use nex_syntax::{DocSyntax, Registry};
use std::ops::Range;

/// Code longer than this stays plain.
const MAX: usize = 200_000;

pub const CSS: &str = "\
.hl-c { color: #5f6b7a; font-style: italic; } .hl-s { color: #0a6b2d; } .hl-n { color: #9a4a00; }
.hl-k { color: #a3208f; } .hl-f { color: #0b57c2; } .hl-t { color: #6a3fc4; } .hl-a { color: #a5432d; }
@media (prefers-color-scheme: dark) {
  .hl-c { color: #949eab; } .hl-s { color: #8fd694; } .hl-n { color: #f5b06b; }
  .hl-k { color: #e59ad8; } .hl-f { color: #82b4ff; } .hl-t { color: #c3a6ff; } .hl-a { color: #f2a08c; }
}
";

/// The class of a capture (`keyword.control`), if it gets a colour.
fn class(capture: &str) -> Option<&'static str> {
    Some(match capture.split('.').next()? {
        "comment" => "c",
        "string" | "character" | "text" if capture != "text" => "s",
        "number" | "constant" | "boolean" | "float" => "n",
        "keyword" | "preproc" | "conditional" | "repeat" | "include" | "exception" => "k",
        "function" | "method" | "constructor" => "f",
        "type" | "namespace" | "module" => "t",
        "tag" | "attribute" | "property" | "label" => "a",
        _ => return None,
    })
}

#[derive(Default)]
pub struct Highlighter {
    /// Made when the first code comes: most websites have a few languages.
    registry: Option<Registry>,
}

impl Highlighter {
    /// `text` as HTML in colours; None when its language is not known.
    pub fn html(&mut self, lang: &str, text: &str) -> Option<String> {
        let mut out = String::with_capacity(text.len() * 2);
        let mut at = 0;
        for (span, c) in self.spans(lang, text)? {
            let (Some(before), Some(inside)) = (text.get(at..span.start), text.get(span.clone()))
            else {
                continue;
            };
            out.push_str(&esc(before));
            out.push_str(&format!("<span class=\"hl-{c}\">{}</span>", esc(inside)));
            at = span.end;
        }
        out.push_str(&esc(&text[at..]));
        Some(out)
    }

    /// The parts of `text` that get a colour, and the class of each; None
    /// when its language is not known.
    pub fn spans(&mut self, lang: &str, text: &str) -> Option<Vec<(Range<usize>, &'static str)>> {
        // ```rust,ignore and ```{python}
        let lang = lang.trim_start_matches(['{', '.']);
        let lang = lang
            .split([',', ' ', '}', ':'])
            .next()
            .filter(|l| !l.is_empty())?;
        if text.len() > MAX {
            return None;
        }
        let registry = self.registry.get_or_insert_with(Registry::new);
        let config = registry.by_name(&lang.to_ascii_lowercase())?;
        let mut syntax = DocSyntax::new(registry, config);
        syntax.set_text(text.to_string());
        syntax.finish();
        let spans = syntax.highlights(registry, 0..text.len(), &|_| true);
        let known = spans.into_iter().filter_map(|s| {
            let (_, capture) = registry.key(s.key)?;
            Some((s.start..s.end, class(capture)?))
        });
        Some(known.collect())
    }
}
