//! Beyond Notepad++: the tags and properties of notes, as in Obsidian.
//!
//! A note's properties are its YAML front matter, the block between two
//! `---` lines at its very top:
//!
//! ```text
//! ---
//! title: Weekly plan
//! status: draft
//! tags: [work, plans/weekly]
//! aliases:
//!   - Plan
//! ---
//! ```
//!
//! Only the simple YAML that notes use is read: `key: value`, `[a, b]`
//! lists and `- item` lists under a key. The tags of a note are those of
//! its `tags` (or `tag`) property and the `#tags` in its text, outside code.
//! A tag may be nested (`plans/weekly`); `#plans` then finds it too.
//!
//! [`Query`] is the little search language of the Tags panel and of the
//! graph's filter (see [`Query::parse`]).

/// A property of a note: its key and its values (one, or the items of a
/// list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub key: String,
    pub values: Vec<String>,
}

/// What a note says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteMeta {
    /// The front matter's properties, in their order.
    pub props: Vec<Property>,
    /// The tags, lower case, without `#`, each once, in the order they
    /// come.
    pub tags: Vec<String>,
}

impl NoteMeta {
    /// The values of property `key` (case ignored).
    pub fn prop(&self, key: &str) -> Option<&[String]> {
        self.props
            .iter()
            .find(|p| p.key.eq_ignore_ascii_case(key))
            .map(|p| p.values.as_slice())
    }

    /// Whether the note has `tag` or a tag nested in it.
    pub fn has_tag(&self, tag: &str) -> bool {
        let want = normalize_tag(tag);
        !want.is_empty()
            && self.tags.iter().any(|t| {
                t == &want || (t.starts_with(&want) && t.as_bytes().get(want.len()) == Some(&b'/'))
            })
    }
}

/// A tag as kept: lower case, without `#` and the slashes around it.
pub fn normalize_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches('#')
        .trim_matches('/')
        .to_lowercase()
}

/// The front matter of `text`: its lines and the line the body starts on.
/// None when the text does not start with a `---` line that is closed.
fn front_matter(text: &str) -> Option<(Vec<&str>, usize)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut out = Vec::new();
    for (i, l) in lines.enumerate() {
        let t = l.trim_end();
        if t == "---" || t == "..." {
            return Some((out, i + 2));
        }
        out.push(l);
    }
    None
}

/// A YAML scalar without its quotes.
fn unquote(v: &str) -> String {
    let v = v.trim();
    // a comment after a value: `key: value # note`
    let v = if v.starts_with('"') || v.starts_with('\'') {
        v
    } else {
        v.split(" #").next().unwrap_or(v).trim()
    };
    for q in ['"', '\''] {
        if v.len() >= 2 && v.starts_with(q) && v.ends_with(q) {
            return v[1..v.len() - 1].to_string();
        }
    }
    v.to_string()
}

/// The items of `[a, "b", c]`.
fn flow_list(v: &str) -> Vec<String> {
    v.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(unquote)
        .filter(|s| !s.is_empty())
        .collect()
}

/// The properties of front matter lines.
fn parse_props(lines: &[&str]) -> Vec<Property> {
    let mut props: Vec<Property> = Vec::new();
    for raw in lines {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indented = line.len() != trimmed.len();
        // `- item` under the last key
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| (trimmed == "-").then_some(""))
        {
            if let Some(last) = props.last_mut() {
                let v = unquote(item);
                if !v.is_empty() {
                    last.values.push(v);
                }
            }
            continue;
        }
        if indented {
            // nested maps are not read
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = unquote(key);
        if key.is_empty() {
            continue;
        }
        let value = value.trim();
        let values = if value.starts_with('[') {
            flow_list(value)
        } else if value.is_empty() || value == "|" || value == ">" {
            Vec::new()
        } else {
            vec![unquote(value)]
        };
        props.push(Property { key, values });
    }
    props
}

/// Whether `c` may be in a `#tag`.
fn tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

/// The `#tags` of a line of text: a `#` at the start or after a space
/// or bracket, then letters, digits, `_`, `-` or `/`, not only digits
/// (`#1` is no tag). Inline `code` is skipped.
pub fn inline_tags(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut in_code = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        let starts = i == 0 || chars[i - 1].is_whitespace() || "([{,;".contains(chars[i - 1]);
        if c == '#' && !in_code && starts {
            let mut j = i + 1;
            while j < chars.len() && tag_char(chars[j]) {
                j += 1;
            }
            let tag: String = chars[i + 1..j].iter().collect();
            let tag = tag.trim_end_matches(['/', '-']);
            if !tag.is_empty()
                && !tag
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '/' || c == '-')
            {
                out.push(normalize_tag(tag));
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    out
}

/// The tags and properties of a note's text.
pub fn parse(text: &str) -> NoteMeta {
    let (props, body_from) = match front_matter(text) {
        Some((lines, from)) => (parse_props(&lines), from),
        None => (Vec::new(), 0),
    };
    let mut tags: Vec<String> = Vec::new();
    let mut push = |t: String| {
        if !t.is_empty() && !tags.contains(&t) {
            tags.push(t);
        }
    };
    for p in &props {
        if p.key.eq_ignore_ascii_case("tags") || p.key.eq_ignore_ascii_case("tag") {
            for v in &p.values {
                // `tags: a, b` or `tags: a b` on one line
                for t in v.split([',', ' ']) {
                    push(normalize_tag(t));
                }
            }
        }
    }
    if text.contains('#') {
        let mut fence: Option<&str> = None;
        for line in text.lines().skip(body_from) {
            let t = line.trim_start();
            if let Some(f) = fence {
                if t.starts_with(f) {
                    fence = None;
                }
                continue;
            }
            if t.starts_with("```") {
                fence = Some("```");
                continue;
            }
            if t.starts_with("~~~") {
                fence = Some("~~~");
                continue;
            }
            // an indented code block
            if line.starts_with("    ") || line.starts_with('\t') {
                continue;
            }
            for tag in inline_tags(line) {
                push(tag);
            }
        }
    }
    NoteMeta { props, tags }
}

// ----- queries ---------------------------------------------------------------

/// One condition of a [`Query`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// `#tag` or `tag:tag`: has the tag or one nested in it.
    Tag(String),
    /// `key:value`: a value of property `key` contains `value`.
    Prop(String, String),
    /// `key=value`: a value of property `key` is `value`.
    PropIs(String, String),
    /// `has:key` or `key:`: the note has property `key`.
    Has(String),
    /// `path:text` (or `file:`): the note's path contains `text`.
    Path(String),
    /// A word: the note's name, path, tags or a property value contains
    /// it.
    Word(String),
}

/// A search of notes: words joined by AND, groups joined by `OR`. A `-`
/// in front of a word leaves out the notes it matches.
///
/// `#idea -#done status:draft OR has:due "weekly plan"`
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// The groups: a note matches when all the terms of one group do.
    /// Each term goes with `true` when it is negated.
    pub groups: Vec<Vec<(bool, Term)>>,
}

/// The words of a query: split at spaces, `"quoted words"` kept together.
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl Query {
    pub fn parse(s: &str) -> Query {
        let mut groups = vec![Vec::new()];
        for w in words(s) {
            if w == "OR" || w == "|" {
                groups.push(Vec::new());
                continue;
            }
            let (neg, w) = match w.strip_prefix('-') {
                Some(rest) if !rest.is_empty() => (true, rest.to_string()),
                _ => (false, w),
            };
            let term = if let Some(t) = w.strip_prefix('#') {
                Term::Tag(normalize_tag(t))
            } else if let Some((k, v)) = w.split_once('=') {
                Term::PropIs(k.to_lowercase(), v.to_lowercase())
            } else if let Some((k, v)) = w.split_once(':') {
                let (k, v) = (k.to_lowercase(), v.to_lowercase());
                match k.as_str() {
                    "tag" | "tags" => Term::Tag(normalize_tag(&v)),
                    "has" => Term::Has(v),
                    "path" | "file" => Term::Path(v),
                    _ if v.is_empty() => Term::Has(k),
                    _ => Term::Prop(k, v),
                }
            } else {
                Term::Word(w.to_lowercase())
            };
            if matches!(&term, Term::Tag(t) | Term::Has(t) | Term::Word(t) if t.is_empty()) {
                continue;
            }
            groups.last_mut().unwrap().push((neg, term));
        }
        groups.retain(|g| !g.is_empty());
        Query { groups }
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Whether the note at `rel` with `meta` matches. An empty query
    /// matches every note.
    pub fn matches(&self, rel: &str, meta: &NoteMeta) -> bool {
        if self.groups.is_empty() {
            return true;
        }
        let rel = rel.to_lowercase();
        self.groups.iter().any(|g| {
            g.iter()
                .all(|(neg, term)| term_matches(term, &rel, meta) != *neg)
        })
    }
}

fn term_matches(term: &Term, rel: &str, meta: &NoteMeta) -> bool {
    let values = |k: &str| meta.prop(k).unwrap_or(&[]);
    match term {
        Term::Tag(t) => meta.has_tag(t),
        Term::Prop(k, v) => values(k)
            .iter()
            .any(|x| x.to_lowercase().contains(v.as_str())),
        Term::PropIs(k, v) => values(k).iter().any(|x| x.to_lowercase() == *v),
        Term::Has(k) => meta.prop(k).is_some(),
        Term::Path(p) => rel.replace('\\', "/").contains(p.as_str()),
        Term::Word(w) => {
            rel.contains(w.as_str())
                || meta.tags.iter().any(|t| t.contains(w.as_str()))
                || meta
                    .props
                    .iter()
                    .flat_map(|p| p.values.iter())
                    .any(|x| x.to_lowercase().contains(w.as_str()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_front_matter() {
        let m = parse(
            "---\ntitle: \"Weekly plan\"\nstatus: draft # for now\ntags: [Work, plans/weekly]\naliases:\n  - Plan\n  - 'The plan'\nnested:\n  a: 1\n---\n# Weekly plan\n",
        );
        assert_eq!(m.prop("title"), Some(&["Weekly plan".to_string()][..]));
        assert_eq!(m.prop("STATUS"), Some(&["draft".to_string()][..]));
        assert_eq!(
            m.prop("aliases"),
            Some(&["Plan".to_string(), "The plan".to_string()][..])
        );
        assert_eq!(m.prop("nested"), Some(&[][..]));
        assert_eq!(m.tags, vec!["work", "plans/weekly"]);
        assert!(m.has_tag("plans"));
        assert!(m.has_tag("#Plans/Weekly"));
        assert!(!m.has_tag("plan"));
    }

    #[test]
    fn no_front_matter() {
        assert!(parse("title: x\n---\n").props.is_empty());
        assert!(parse("---\ntitle: never closed\n").props.is_empty());
        let m = parse("\u{feff}---\ntags: a, b\n---\n");
        assert_eq!(m.tags, vec!["a", "b"]);
        let m = parse("---\ntags:\n- one\n- two\n...\nbody\n");
        assert_eq!(m.tags, vec!["one", "two"]);
    }

    #[test]
    fn reads_inline_tags() {
        assert_eq!(
            inline_tags("#idea and (#todo) not a#b"),
            vec!["idea", "todo"]
        );
        assert_eq!(inline_tags("issue #12 and #2026-12"), Vec::<String>::new());
        assert_eq!(
            inline_tags("`#code` but #Real/Nested/"),
            vec!["real/nested"]
        );
        assert!(inline_tags("# Heading").is_empty());
        assert!(inline_tags("## Heading").is_empty());
        let m = parse("---\ntags: [a]\n---\nText #b #a\n```\n#not\n```\n    #indented\nend #c\n");
        assert_eq!(m.tags, vec!["a", "b", "c"]);
    }

    #[test]
    fn queries() {
        let m = parse("---\nstatus: Draft\ndue: 2026-12-24\ntags: [work, idea/new]\n---\n");
        let q = |s: &str| Query::parse(s).matches("notes/Plan.md", &m);
        assert!(q(""));
        assert!(q("#idea"));
        assert!(q("tag:work #idea/new"));
        assert!(!q("#idea -#work"));
        assert!(q("status:dra"));
        assert!(q("status=draft"));
        assert!(!q("status=dra"));
        assert!(q("has:due"));
        assert!(q("due:"));
        assert!(!q("has:owner"));
        assert!(q("path:notes/"));
        assert!(q("plan"));
        assert!(q("#missing OR status:draft"));
        assert!(!q("#missing OR -#work"));
        assert!(q("\"2026-12\""));
        assert_eq!(
            Query::parse("-#a b").groups,
            vec![vec![
                (true, Term::Tag("a".into())),
                (false, Term::Word("b".into()))
            ]]
        );
        assert!(Query::parse(" OR  # ").is_empty());
    }
}
