//! The HTML of draw.io's labels, as styled text.

use crate::geom::{Align, Color, Face, Span};

#[derive(Clone, Debug, Default)]
pub struct Rich {
    pub spans: Vec<Span>,
    /// There is more than plain text and line breaks.
    pub styled: bool,
}

#[derive(Clone)]
struct Open {
    tag: String,
    style: Span,
    pre: bool,
    /// The number of the next item of a list; 0 for bullets.
    list: Option<usize>,
}

const BLOCKS: &[&str] = &[
    "div",
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "table",
    "tr",
    "tbody",
    "blockquote",
    "pre",
    "section",
];

/// The character an entity stands for.
fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let v = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(v);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "bull" => '•',
        "middot" => '·',
        "laquo" => '«',
        "raquo" => '»',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "times" => '×',
        "deg" => '°',
        "euro" => '€',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        _ => return None,
    })
}

fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match rest[1..].find(';').filter(|n| *n < 12) {
            Some(n) if entity(&rest[1..=n]).is_some() => {
                out.extend(entity(&rest[1..=n]));
                rest = &rest[n + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = low[from..].find(name) {
        let at = from + i;
        let after = low[at + name.len()..].trim_start();
        let before = low[..at].chars().last();
        if after.starts_with('=') && before.is_some_and(char::is_whitespace) {
            let skip = tag.len() - after.len() + 1;
            let v = tag[skip..].trim_start();
            return Some(decode(match v.chars().next() {
                Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or(""),
                _ => v
                    .split(|c: char| c.is_whitespace() || c == '>')
                    .next()
                    .unwrap_or(""),
            }));
        }
        from = at + name.len();
    }
    None
}

pub fn face(family: &str) -> Face {
    let f = family.to_ascii_lowercase();
    let has = |v: &[&str]| v.iter().any(|x| f.contains(x));
    if has(&["courier", "mono", "consol", "code", "menlo"]) {
        Face::Mono
    } else if has(&[
        "excali",
        "virgil",
        "comic",
        "patrick",
        "caveat",
        "indie",
        "architects",
        "cursive",
    ]) {
        Face::Hand
    } else if has(&["sans"]) {
        Face::Sans
    } else if has(&[
        "times", "georgia", "serif", "garamond", "palatino", "cambria",
    ]) {
        Face::Serif
    } else {
        Face::Sans
    }
}

/// Reads `html`; `base` is the style of the label itself.
pub fn parse(html: &str, base: &Span) -> Rich {
    let mut out = Rich::default();
    let mut stack: Vec<Open> = Vec::new();
    let mut style = Span {
        text: String::new(),
        ..base.clone()
    };
    let mut pre = false;
    // a line break that is only made when more text follows
    let mut wait = false;
    // there is something on the line already
    let mut any = false;
    let mut space = true;
    let mut rest = html;
    let push = |out: &mut Rich, style: &Span, text: &str| {
        if text.is_empty() {
            return;
        }
        if let Some(l) = out.spans.last_mut() {
            let same = Span {
                text: String::new(),
                ..l.clone()
            } == *style;
            if same {
                l.text.push_str(text);
                return;
            }
        }
        out.spans.push(Span {
            text: text.into(),
            ..style.clone()
        });
    };
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->").map_or("", |x| x.1);
            continue;
        }
        let tag = rest.starts_with('<')
            && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        if !tag {
            // the first character may be a "<" that is just text
            let first = rest.chars().next().map_or(1, char::len_utf8);
            let end = rest[first..].find('<').map_or(rest.len(), |i| i + first);
            let text = decode(&rest[..end]);
            rest = &rest[end..];
            let mut shown = String::new();
            if pre {
                shown = text;
            } else {
                for c in text.chars() {
                    if matches!(c, ' ' | '\n' | '\t' | '\r') {
                        if !space {
                            shown.push(' ');
                        }
                        space = true;
                    } else {
                        shown.push(c);
                        space = false;
                    }
                }
            }
            if shown.is_empty() || (wait && shown.trim_matches(' ').is_empty()) {
                continue;
            }
            if wait && any {
                push(&mut out, &style, "\n");
            }
            wait = false;
            any = true;
            push(&mut out, &style, &shown.replace('\u{a0}', " "));
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let inner = &rest[1..end];
        rest = &rest[end + 1..];
        let closing = inner.starts_with('/');
        let name: String = inner
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        let block = BLOCKS.contains(&name.as_str());
        if closing {
            if let Some(i) = stack.iter().rposition(|o| o.tag == name) {
                let o = stack[i].clone();
                stack.truncate(i);
                style = o.style;
                pre = o.pre;
            }
            if block {
                wait = true;
                space = true;
            } else if matches!(name.as_str(), "td" | "th") {
                push(&mut out, &style, "  ");
            }
            continue;
        }
        match name.as_str() {
            "br" => {
                if wait && any {
                    push(&mut out, &style, "\n");
                }
                wait = false;
                any = false;
                push(&mut out, &style, "\n");
                space = true;
                continue;
            }
            "hr" => {
                if any {
                    push(&mut out, &style, "\n");
                }
                let mut rule = style.clone();
                rule.size = 6.0;
                push(&mut out, &rule, "\u{2}");
                any = true;
                wait = true;
                space = true;
                out.styled = true;
                continue;
            }
            "img" | "input" | "wbr" | "col" | "meta" | "link" | "" => continue,
            "style" | "script" | "title" => {
                let close = format!("</{name}");
                rest = match rest.to_ascii_lowercase().find(&close) {
                    Some(i) => rest[i..].split_once('>').map_or("", |x| x.1),
                    None => "",
                };
                continue;
            }
            _ => {}
        }
        if inner.ends_with('/') {
            continue;
        }
        stack.push(Open {
            tag: name.clone(),
            style: style.clone(),
            pre,
            list: match name.as_str() {
                "ul" => Some(0),
                "ol" => Some(1),
                _ => None,
            },
        });
        if stack.len() > 200 {
            break;
        }
        if block {
            wait = true;
            space = true;
        }
        if !matches!(name.as_str(), "div" | "br" | "body" | "html") || inner.contains("style") {
            out.styled = true;
        }
        match name.as_str() {
            "b" | "strong" | "th" => style.bold = true,
            "i" | "em" | "cite" => style.italic = true,
            "u" | "ins" => style.underline = true,
            "s" | "strike" | "del" => style.strike = true,
            "sub" | "sup" | "small" => style.size *= 0.8,
            "code" | "tt" | "kbd" => style.face = Face::Mono,
            "pre" => {
                pre = true;
                style.face = Face::Mono;
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let k = [2.0, 1.5, 1.17, 1.0, 0.83, 0.67][(name.as_bytes()[1] - b'1') as usize];
                style.size = base.size * k;
                style.bold = true;
            }
            "li" => {
                let depth = stack.iter().filter(|o| o.list.is_some()).count();
                let mark = match stack.iter_mut().rev().find_map(|o| o.list.as_mut()) {
                    Some(0) | None => "• ".to_string(),
                    Some(n) => {
                        *n += 1;
                        format!("{}. ", *n - 1)
                    }
                };
                if any {
                    push(&mut out, &style, "\n");
                }
                wait = false;
                any = true;
                push(&mut out, &style, &format!("{}{mark}", "   ".repeat(depth)));
            }
            _ => {}
        }
        if name == "font" {
            if let Some(c) = attribute(inner, "color") {
                style.color = Color::parse(&c).or(style.color);
            }
            if let Some(f) = attribute(inner, "face") {
                style.face = face(&f);
            }
            if let Some(n) = attribute(inner, "size").and_then(|v| v.parse::<usize>().ok()) {
                style.size = [10.0, 10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0][n.min(7)];
            }
        }
        let align = |v: &str| match v.trim() {
            "left" | "start" => Some(Align::Start),
            "center" => Some(Align::Middle),
            "right" | "end" => Some(Align::End),
            _ => None,
        };
        if let Some(a) = attribute(inner, "align") {
            style.align = align(&a);
        }
        for part in attribute(inner, "style").unwrap_or_default().split(';') {
            let Some((k, v)) = part.split_once(':') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "color" => style.color = Color::parse(v).or(style.color),
                "background" | "background-color" => {
                    style.background = Color::parse(v);
                }
                "font-weight" => {
                    style.bold =
                        matches!(v, "bold" | "bolder") || v.parse::<f64>().is_ok_and(|n| n >= 600.0)
                }
                "font-style" => style.italic = v == "italic",
                "font-family" => style.face = face(v),
                "font-size" => {
                    let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
                    if let Ok(n) = digits.trim().parse::<f64>() {
                        let n = match &v[digits.len()..] {
                            "em" | "rem" => n * style.size,
                            "%" => n / 100.0 * style.size,
                            "pt" => n * 4.0 / 3.0,
                            _ => n,
                        };
                        if n > 0.0 && n < 1000.0 {
                            style.size = n;
                        }
                    }
                }
                "text-decoration" | "text-decoration-line" => {
                    style.underline |= v.contains("underline");
                    style.strike |= v.contains("line-through");
                }
                "text-align" => {
                    style.align = align(v);
                }
                _ => {}
            }
        }
    }
    // a break at the very end does not make a line
    if let Some(l) = out.spans.last_mut() {
        if l.text.ends_with('\n') {
            l.text.pop();
        }
    }
    out
}

/// The text without its styles.
pub fn plain(html: &str) -> String {
    parse(html, &Span::default())
        .spans
        .into_iter()
        .map(|s| s.text.replace(crate::text::RULE, ""))
        .collect()
}

/// Text as HTML that shows it.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "<br>")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Span {
        Span {
            size: 12.0,
            ..Default::default()
        }
    }

    #[test]
    fn blocks_and_breaks() {
        assert_eq!(plain("a<br>b<div>c</div><div>d</div>"), "a\nb\nc\nd");
        assert_eq!(plain("<div>a</div><div><br></div><div>b</div>"), "a\n\nb");
        assert_eq!(plain("<ul><li>x</li><li>y</li></ul>"), "   • x\n   • y");
        assert_eq!(
            plain("  a \n b&nbsp;&amp;&lt;3 &no; 1 < 2"),
            "a b &<3 &no; 1 < 2"
        );
        assert_eq!(plain(&escape("a < b\n&amp;")), "a < b\n&amp;");
    }

    #[test]
    fn styles() {
        let r = parse(
            "<b>T</b><font color=\"#ff0000\" style=\"font-size: 20px\">u</font><p style='text-align:center'>v</p>",
            &base(),
        );
        assert!(r.styled && r.spans[0].bold && !r.spans[1].bold);
        assert_eq!(r.spans[1].size, 20.0);
        assert_eq!(r.spans[1].color, Some(Color([255, 0, 0, 255])));
        assert_eq!(r.spans.last().unwrap().align, Some(Align::Middle));
        assert!(!parse("a<br/>b<div>c</div>", &base()).styled);
        for odd in [
            "<",
            "<b",
            "</b>",
            "<a href='",
            "<!--",
            "<li>",
            "ž<ž",
            "<style>x",
        ] {
            parse(odd, &base());
        }
    }
}
