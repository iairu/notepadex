//! Cutting a file into the passages that are found: a function with its
//! comment, a section of a note under its heading, and pieces of the ones
//! that are too long for an embedding model.

/// The most characters of a passage: what every embedding model takes
/// (about 500 tokens).
const MAX: usize = 1500;
/// A passage shorter than this goes on into the next section.
const MIN: usize = 240;
/// The characters of one line that count; the rest is data.
const MAX_LINE: usize = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Its lines, from 0, the end not included.
    pub start: usize,
    pub end: usize,
    /// The headings above it ("Setup > Windows") or its function.
    pub title: String,
    pub text: String,
}

impl Chunk {
    /// What the model reads: the file and the title say what the text is
    /// about when the text itself does not.
    pub fn input(&self, rel: &str) -> String {
        if self.title.is_empty() {
            format!("{rel}\n{}", self.text)
        } else {
            format!("{rel}: {}\n{}", self.title, self.text)
        }
    }
}

/// What is known of a line: how good a place it is to begin a passage
/// (3 a heading or function, 2 text after a blank line at the margin, 1
/// text after a blank line) and the title it is under.
#[derive(Clone, Default)]
struct Line {
    cut: u8,
    title: usize,
}

/// The title and the cuts of a note's lines.
fn note_lines(lines: &[&str], titles: &mut Vec<String>) -> Vec<Line> {
    let mut out = vec![Line::default(); lines.len()];
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut fence: Option<&str> = None;
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
        } else if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
        } else if let Some(h) = crate::todo::scan::heading(line) {
            let level = line.len() - line.trim_start_matches('#').len();
            stack.retain(|(l, _)| *l < level);
            stack.push((level, h.trim_end_matches('#').trim().to_string()));
            let path: Vec<&str> = stack.iter().map(|(_, h)| h.as_str()).collect();
            titles.push(path.join(" > "));
            out[i].cut = 3;
        }
        out[i].title = titles.len() - 1;
    }
    out
}

/// A line of a comment or an attribute, which belongs to what follows.
fn leads(line: &str) -> bool {
    let t = line.trim_start();
    ["//", "/*", "*", "#", "@", "--", "\"\"\"", "'''", ";;"]
        .iter()
        .any(|p| t.starts_with(p))
}

fn code_lines(name: &str, text: &str, lines: &[&str], titles: &mut Vec<String>) -> Vec<Line> {
    let mut out = vec![Line::default(); lines.len()];
    let mut from = 0;
    for s in crate::panels::symbols(name, text) {
        if s.line >= lines.len() {
            break;
        }
        let mut at = s.line;
        while at > from && leads(lines[at - 1]) {
            at -= 1;
        }
        titles.push(s.name.trim().to_string());
        for l in &mut out[at..] {
            l.title = titles.len() - 1;
        }
        out[at].cut = 3;
        from = s.line + 1;
    }
    out
}

/// The passages of a file named `name`.
pub fn chunks(name: &str, text: &str, note: bool) -> Vec<Chunk> {
    let lines: Vec<&str> = text.lines().collect();
    let mut titles = vec![String::new()];
    let mut known = if note {
        note_lines(&lines, &mut titles)
    } else {
        code_lines(name, text, &lines, &mut titles)
    };
    for i in 1..lines.len() {
        if known[i].cut == 0 && lines[i - 1].trim().is_empty() && !lines[i].trim().is_empty() {
            known[i].cut = if lines[i].starts_with([' ', '\t']) {
                1
            } else {
                2
            };
        }
    }
    let size = |i: usize| lines[i].len().min(MAX_LINE) + 1;
    let mut out = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        if lines[start].trim().is_empty() {
            start += 1;
            continue;
        }
        let mut end = start;
        let mut chars = 0;
        // the best place to cut so far, for a section that is too long
        let mut best: Option<(u8, usize)> = None;
        while end < lines.len() {
            let cut = known[end].cut;
            if end > start {
                if cut == 3 && chars >= MIN {
                    break;
                }
                if chars + size(end) > MAX {
                    if let Some((_, at)) = best {
                        end = at;
                    }
                    break;
                }
                if cut > 0 && chars >= MAX / 3 && best.is_none_or(|(b, _)| cut >= b) {
                    best = Some((cut, end));
                }
            }
            chars += size(end);
            end += 1;
        }
        let mut last = end;
        while last > start && lines[last - 1].trim().is_empty() {
            last -= 1;
        }
        // a short beginning (imports, front matter) joined to a section
        // has the section's title
        let title = (start..last)
            .map(|i| &titles[known[i].title])
            .find(|t| !t.is_empty())
            .cloned()
            .unwrap_or_default();
        let mut body = String::new();
        for l in &lines[start..last] {
            body.push_str(cut_at(l, MAX_LINE));
            body.push('\n');
        }
        // a lone bracket or rule says nothing
        if body.chars().filter(|c| c.is_alphanumeric()).count() >= 12 {
            out.push(Chunk {
                start,
                end: last,
                title,
                text: body,
            });
        }
        start = end;
    }
    out
}

/// `text` cut at the last character that ends within `max` bytes.
pub fn cut_at(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_cut_at_its_headings() {
        let para =
            "Some words about this part of the house, long enough to stand alone. ".repeat(5);
        let text = format!(
            "# House\n\n{para}\n\n## Heating\n\n{para}\n\n```\n# not a heading\n```\n\n## Roof ##\n\n{para}\n"
        );
        let c = chunks("house.md", &text, true);
        let titles: Vec<&str> = c.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["House", "House > Heating", "House > Roof"]);
        assert!(c[1].text.contains("# not a heading"));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[c[2].start], "## Roof ##");
        assert!(c[1]
            .input("house.md")
            .starts_with("house.md: House > Heating\n"));
    }

    #[test]
    fn a_function_keeps_its_comment() {
        let body = "    let total = prices.iter().sum::<f64>();\n".repeat(8);
        let text = format!(
            "use std::fs;\n\n/// Adds the prices.\n#[inline]\npub fn add() {{\n{body}}}\n\n/// Takes one away.\nfn remove() {{\n{body}}}\n"
        );
        let c = chunks("shop.rs", &text, false);
        assert_eq!(c.last().unwrap().title, "remove");
        assert!(c.last().unwrap().text.starts_with("/// Takes one away."));
        assert_eq!(c[0].title, "add");
    }

    #[test]
    fn long_text_is_cut_and_nothing_is_lost() {
        let text = (0..400)
            .map(|i| {
                format!(
                    "line number {i} of the long žltý text\n{}",
                    if i % 9 == 0 { "\n" } else { "" }
                )
            })
            .collect::<String>();
        let c = chunks("a.txt", &text, true);
        assert!(c.len() > 5);
        assert!(c.iter().all(|c| c.text.len() <= MAX));
        let all: String = c.iter().map(|c| c.text.as_str()).collect();
        for i in 0..400 {
            assert!(all.contains(&format!("number {i} of")), "{i}");
        }
        assert!(c.windows(2).all(|w| w[0].end <= w[1].start));
        // one endless line
        let c = chunks("a.txt", &"ž".repeat(5000), true);
        assert_eq!(c.len(), 1);
        assert!(chunks("a.txt", "\n\n---\n", true).is_empty());
    }
}
