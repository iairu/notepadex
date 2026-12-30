//! What Live Markdown Editing shows beyond CommonMark, for the Markdown
//! Preview and for print: `==highlighted==` text, `#tags`, web addresses,
//! `[[links]]` to notes, and callouts of every kind with their own titles.
//!
//! The preview (the vendored egui_commonmark) and print (nex_convert) both
//! read Markdown with pulldown-cmark; [`preview`] and [`print`] go over what
//! it read before either sees it.

use crate::live_blocks::Callout;
use nex_convert::{Inline, TAG};
use pulldown_cmark::{CowStr, Event, LinkType, Tag, TagEnd};
use std::ops::Range;

type Events<'e> = Vec<(Event<'e>, Range<usize>)>;

/// What the address of a `[[note]]` starts with in the preview; the name
/// follows as it is written.
pub const NOTE: &str = "nex-note:";

/// For the preview: links to notes can be clicked there.
pub fn preview(events: Events) -> Events {
    enrich(events, true)
}

/// For print: links to notes are their text.
pub fn print(events: Events) -> Events {
    enrich(events, false)
}

fn enrich(events: Events, notes: bool) -> Events {
    let mut out = Vec::with_capacity(events.len());
    // the inline events of one line, as the live editor draws lines
    let mut line: Events = Vec::new();
    let mut links = Links::default();
    // in code, front matter and HTML
    let mut raw = false;
    for (event, range) in events {
        match &event {
            Event::Start(Tag::CodeBlock(_) | Tag::MetadataBlock(_) | Tag::HtmlBlock) => raw = true,
            Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_) | TagEnd::HtmlBlock) => {
                raw = false
            }
            _ => {}
        }
        if raw || !inline(&event) {
            finish(&mut line, &mut links, &mut out);
            out.push((event, range));
            continue;
        }
        let event = note_link(event, notes, &mut links);
        // `[`, `!note` and `]` come one by one
        match (line.last_mut(), &event) {
            (Some((Event::Text(before), at)), Event::Text(t)) => {
                *before = CowStr::from(format!("{before}{t}"));
                at.end = range.end;
            }
            _ => line.push((event, range)),
        }
    }
    finish(&mut line, &mut links, &mut out);
    out
}

/// Whether `e` is part of a line of text.
fn inline(e: &Event) -> bool {
    match e {
        Event::Start(t) => matches!(
            t,
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
        ),
        Event::End(t) => matches!(
            t,
            TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image
        ),
        Event::Text(_)
        | Event::Code(_)
        | Event::InlineHtml(_)
        | Event::InlineMath(_)
        | Event::DisplayMath(_)
        | Event::FootnoteReference(_)
        | Event::TaskListMarker(_) => true,
        _ => false,
    }
}

/// Where the reader is among links and pictures.
#[derive(Default)]
struct Links {
    /// For each picture that is open, whether it became a link.
    embeds: Vec<bool>,
    links: usize,
    pictures: usize,
}

/// `[[Note]]` with an address of its own, and `![[Note]]`, which is no
/// picture, as such a link.
fn note_link<'e>(event: Event<'e>, notes: bool, open: &mut Links) -> Event<'e> {
    let address = |url: CowStr<'e>| match notes {
        true => CowStr::from(format!("{NOTE}{}", url.trim_end_matches('\\'))),
        false => url,
    };
    match event {
        Event::Start(Tag::Link {
            link_type: link_type @ LinkType::WikiLink { .. },
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Link {
            link_type,
            dest_url: address(dest_url),
            title,
            id,
        }),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            let wiki = matches!(link_type, LinkType::WikiLink { .. });
            let note = wiki && !crate::live_images::is_media(&dest_url);
            open.embeds.push(note);
            if note {
                let dest_url = address(dest_url);
                return Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                });
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            })
        }
        Event::End(TagEnd::Image) if open.embeds.pop() == Some(true) => Event::End(TagEnd::Link),
        e => e,
    }
}

/// How a char of a line is shown.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Look {
    mark: bool,
    tag: bool,
    /// `[^1]` without a footnote.
    raised: bool,
    /// The web address it is in, by its number.
    url: Option<usize>,
}

struct Ch {
    c: char,
    /// The event it is in.
    event: usize,
    plain: bool,
    linked: bool,
    /// The `==` around highlighted text.
    gone: bool,
    look: Look,
}

/// Moves `line` to `out`, with what is in its text.
fn finish<'e>(line: &mut Events<'e>, open: &mut Links, out: &mut Events<'e>) {
    if line.is_empty() {
        return;
    }
    let mut chars: Vec<Ch> = Vec::new();
    for (event, (e, _)) in line.iter().enumerate() {
        let (text, plain) = match e {
            Event::Text(t) if open.pictures == 0 => (t, true),
            Event::Code(t) if open.pictures == 0 => (t, false),
            _ => {
                match e {
                    Event::Start(Tag::Link { .. }) => open.links += 1,
                    Event::End(TagEnd::Link) => open.links = open.links.saturating_sub(1),
                    Event::Start(Tag::Image { .. }) => open.pictures += 1,
                    Event::End(TagEnd::Image) => open.pictures = open.pictures.saturating_sub(1),
                    _ => {}
                }
                continue;
            }
        };
        chars.extend(text.chars().map(|c| Ch {
            c,
            event,
            plain,
            linked: open.links > 0,
            gone: false,
            look: Look::default(),
        }));
    }
    let urls = looks(&mut chars);
    if chars.iter().all(|c| !c.gone && c.look == Look::default()) {
        out.append(line);
        return;
    }
    let mut chars = chars.into_iter().peekable();
    for (n, (e, range)) in line.drain(..).enumerate() {
        if chars.peek().is_none_or(|c| c.event != n) {
            out.push((e, range));
            continue;
        }
        let code = matches!(e, Event::Code(_));
        // each stretch of one look, its styles around it alone: they are
        // never open across bold text or a link that begins within them
        while let Some(first) = chars.next_if(|c| c.event == n) {
            let look = first.look;
            let mut text = String::new();
            text.extend((!first.gone).then_some(first.c));
            while let Some(c) = chars.next_if(|c| c.event == n && c.look == look) {
                text.extend((!c.gone).then_some(c.c));
            }
            if text.is_empty() {
                continue;
            }
            let mut tags = Vec::new();
            tags.extend(look.mark.then_some("mark"));
            tags.extend(look.tag.then_some(TAG));
            tags.extend(look.raised.then_some("sup"));
            let mut put = |e| out.push((e, range.clone()));
            for t in &tags {
                put(Event::InlineHtml(format!("<{t}>").into()));
            }
            if let Some(u) = look.url {
                put(Event::Start(Tag::Link {
                    link_type: LinkType::Autolink,
                    dest_url: urls[u].clone().into(),
                    title: "".into(),
                    id: "".into(),
                }));
            }
            put(match code {
                true => Event::Code(text.into()),
                false => Event::Text(text.into()),
            });
            if look.url.is_some() {
                put(Event::End(TagEnd::Link));
            }
            for t in tags.iter().rev() {
                put(Event::InlineHtml(format!("</{t}>").into()));
            }
        }
    }
}

/// Finds what is in the chars of a line, as crate::live_markdown does, and
/// gives the web addresses.
fn looks(chars: &mut [Ch]) -> Vec<String> {
    let text: Vec<char> = chars.iter().map(|c| c.c).collect();
    if text.windows(2).any(|w| w == ['=', '=']) {
        for (a, b) in crate::md_format::highlights(&text, |i| chars[i].plain) {
            for (k, c) in chars[a..b].iter_mut().enumerate() {
                c.look.mark = true;
                c.gone = k < 2 || k >= b - a - 2;
            }
        }
    }
    let mut seen: Vec<&mut Ch> = chars.iter_mut().filter(|c| !c.gone).collect();
    let text: Vec<char> = seen.iter().map(|c| c.c).collect();
    let free = |part: &[&mut Ch]| {
        let first = &part[0];
        part.iter()
            .all(|c| c.plain && !c.linked && c.event == first.event && c.look.url.is_none())
    };
    let mut urls = Vec::new();
    if text.contains(&':') || text.contains(&'.') {
        for (a, b) in crate::links::find(&text) {
            // (in one piece, so that it is one link)
            let mark = seen[a].look.mark;
            if free(&seen[a..b]) && seen[a..b].iter().all(|c| c.look.mark == mark) {
                seen[a..b]
                    .iter_mut()
                    .for_each(|c| c.look.url = Some(urls.len()));
                urls.push(text[a..b].iter().collect());
            }
        }
    }
    for k in 0..text.len() {
        match text[k] {
            '#' if k == 0 || text[k - 1].is_whitespace() => {
                let n = tag_len(&text[k + 1..]);
                let part = &mut seen[k..=k + n];
                if n > 0 && free(part) {
                    part.iter_mut().for_each(|c| c.look.tag = true);
                }
            }
            '[' if text.get(k + 1) == Some(&'^') => {
                let Some(n) = text[k..].iter().position(|c| *c == ']') else {
                    continue;
                };
                let part = &mut seen[k..=k + n];
                if n > 2 && !text[k..k + n].contains(&' ') && free(part) {
                    part.iter_mut().for_each(|c| c.look.raised = true);
                }
            }
            _ => {}
        }
    }
    urls
}

/// How many chars the name of a tag has whose `#` is before `text`; 0 when
/// it is none (`#12`, `# x`).
pub fn tag_len(text: &[char]) -> usize {
    let name = text
        .iter()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'));
    let n = name.count();
    match text[..n].iter().any(|c| c.is_alphabetic()) {
        true => n,
        false => 0,
    }
}

/// A callout's kind, its name to show when it has no title, and where in
/// `text`, the first of a quote, what follows `[!name]` begins (bytes).
pub fn callout_start(text: &str) -> Option<(Callout, String, usize)> {
    const QUOTE: &str = "> ";
    if !text.starts_with("[!") {
        return None;
    }
    let line = format!("{QUOTE}{text}");
    let (what, name, after) = crate::live_blocks::callout_of(&line)?;
    let name: String = line.chars().skip(name.start).take(name.len()).collect();
    let after: usize = line.chars().take(after).map(char::len_utf8).sum();
    Some((what, titled(&name), after - QUOTE.len()))
}

/// `warning` as `Warning`.
pub fn titled(name: &str) -> String {
    let mut c = name.chars();
    let first = c.next().into_iter().flat_map(char::to_uppercase);
    first.chain(c.flat_map(char::to_lowercase)).collect()
}

/// The callout that a quote with this first paragraph is: its kind, its
/// title, and the rest of the paragraph.
pub fn callout(first: &[Inline]) -> Option<(Callout, Vec<Inline>, Vec<Inline>)> {
    let Some(Inline::Text(t)) = first.first() else {
        return None;
    };
    let (what, name, after) = callout_start(t)?;
    let mut title = vec![Inline::Text(t[after..].trim_start().to_string())];
    let mut items = first[1..].iter().cloned();
    title.extend(items.by_ref().take_while(|i| *i != Inline::Break));
    if nex_convert::plain(&title).trim().is_empty() {
        title = vec![Inline::Text(name)];
    }
    Some((what, title, items.collect()))
}

/// How the preview shows all this, on the background `bg`.
pub fn extras(bg: egui::Color32, fg: egui::Color32) -> egui_commonmark::Extras {
    use crate::live_markdown as live;
    egui_commonmark::Extras {
        events: preview,
        callout: |text, bg| {
            let (what, name, after) = callout_start(text)?;
            Some(egui_commonmark::Callout {
                colour: live::callout_colour(what, bg),
                icon: live::icon_of(what),
                name,
                after,
            })
        },
        background: bg,
        mark: live::mark_background(bg),
        tag: live::code_band(fg, bg),
        link: live::link_colour(bg),
        rule: live::mix(bg, fg, 0.25),
        // (its colours of code are fixed)
        plain_code: crate::roles::high(),
    }
}

/// The note, and the heading in it, that a link of the preview goes to.
pub fn note_of(url: &str) -> Option<(String, Option<String>)> {
    let link = url.strip_prefix(NOTE)?;
    let (name, heading) = match link.split_once('#') {
        Some((n, h)) => (n, Some(h.trim().to_string()).filter(|h| !h.is_empty())),
        None => (link, None),
    };
    Some((name.trim().to_string(), heading))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_convert::{Block, Style};

    fn read(text: &str) -> Vec<Block> {
        nex_convert::markdown::read_events(text, &print).blocks
    }

    fn para(text: &str) -> Vec<Inline> {
        match read(text).remove(0) {
            Block::Para(v) => v,
            b => panic!("{b:?}"),
        }
    }

    fn text(t: &str) -> Inline {
        Inline::Text(t.into())
    }

    fn style(s: Style, v: Vec<Inline>) -> Inline {
        Inline::Style(s, v)
    }

    #[test]
    fn highlights_are_marked() {
        let mark = |t: &str| style(Style::Mark, vec![text(t)]);
        assert_eq!(
            para("a ==b c== d"),
            [text("a "), mark("b c"), text(" d")],
            "plain"
        );
        // around and within other styles
        assert_eq!(
            para("==a **b** c=="),
            [
                mark("a"),
                text(" "),
                style(Style::Strong, vec![mark("b")]),
                text(" "),
                mark("c")
            ]
        );
        assert_eq!(
            para("==a [b](http://c.d)=="),
            [
                mark("a"),
                text(" "),
                Inline::Link {
                    url: "http://c.d".into(),
                    title: String::new(),
                    text: vec![mark("b")],
                }
            ]
        );
        // no highlights
        for t in ["a == b == c", "a ==b", "a === b ===", "==a\nb=="] {
            let v = format!("{:?}", para(t));
            assert!(!v.contains("Mark"), "{t}: {v}");
        }
        assert_eq!(para("`==a==`"), [Inline::Code("==a==".into())]);
        let code = read("```\n==a== #b\n```");
        assert!(matches!(&code[0], Block::Code { text, .. } if text.trim() == "==a== #b"));
    }

    #[test]
    fn tags_and_addresses() {
        let tag = |t: &str| style(Style::Tag, vec![text(t)]);
        assert_eq!(
            para("a #b/c-d, #12 e#f `#g`"),
            [
                text("a "),
                tag("#b/c-d"),
                text(", #12 e#f "),
                Inline::Code("#g".into())
            ]
        );
        let link = |t: &str| Inline::Link {
            url: t.into(),
            title: String::new(),
            text: vec![text(t)],
        };
        assert_eq!(
            para("see https://a.b/c#d now"),
            [text("see "), link("https://a.b/c#d"), text(" now")]
        );
        // a link that is one already
        let v = para("[https://a.b](https://a.b)");
        assert_eq!(v, [link("https://a.b")]);
    }

    #[test]
    fn links_to_notes() {
        assert_eq!(nex_convert::plain(&para("a [[B#C|d]] ![[E]]")), "a d E");
        let events = |t: &'static str| {
            let o = pulldown_cmark::Options::ENABLE_WIKILINKS;
            let p = pulldown_cmark::Parser::new_ext(t, o);
            preview(p.into_offset_iter().collect())
        };
        let urls = |t| -> Vec<String> {
            events(t)
                .into_iter()
                .filter_map(|e| match e.0 {
                    Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url.to_string()),
                    Event::Start(Tag::Image { dest_url, .. }) => Some(format!("!{dest_url}")),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            urls("[[B#C|d]] ![[E]] ![[f.png]]"),
            ["nex-note:B#C", "nex-note:E", "!f.png"]
        );
        assert_eq!(
            note_of("nex-note:B#C"),
            Some(("B".into(), Some("C".into())))
        );
        assert_eq!(
            note_of("nex-note:#C"),
            Some((String::new(), Some("C".into())))
        );
        assert_eq!(note_of("http://b"), None);
    }

    #[test]
    fn callouts_of_every_kind() {
        let of = |t: &str| {
            let Block::Quote { blocks, .. } = read(t).remove(0) else {
                panic!("{t}");
            };
            let Block::Para(v) = &blocks[0] else {
                panic!("{t}");
            };
            callout(v)
                .map(|(k, title, rest)| (k, nex_convert::plain(&title), nex_convert::plain(&rest)))
        };
        let is = |k, title: &str, rest: &str| Some((k, title.to_string(), rest.to_string()));
        assert_eq!(
            of("> [!bug] It *broke*\n> again"),
            is(Callout::Danger, "It broke", "again")
        );
        assert_eq!(of("> [!INFO]-\n> x"), is(Callout::Note, "Info", "x"));
        assert_eq!(
            of("> [!warning] Žofia\n>\n> x"),
            is(Callout::Warning, "Žofia", "")
        );
        assert_eq!(of("> a [!note] b"), None);
        assert_eq!(of("> [!] b"), None);
    }
}
