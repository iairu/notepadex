//! Beyond Notepad++: View > Live Markdown Editing, Markdown rendered in
//! place while it is typed, as in Typora and Obsidian's Live Preview.
//!
//! The editor stays the editor: every line keeps its row, and the line
//! being edited (any line a caret or selection touches) shows its source.
//! The other lines of a Markdown document are drawn rendered: headings
//! larger and bold without their `#`, bold, italic, strikethrough and code
//! without their markers, links as their text, bullets, task boxes (a
//! click ticks them), quotes with a bar, rules as lines, and fenced code
//! on a band. Turning it off shows the plain source again. Pictures show
//! on rows under their lines (live_images).

use egui::text::{CCursor, LayoutJob, TextFormat};
use egui::{pos2, vec2, Color32, FontId, Painter, Rect, Stroke};
use nex_core::Document;
use std::collections::BTreeMap;
use std::sync::Arc;

pub const CMD_LIVE_MARKDOWN: i32 = 904_800;
pub const TITLE: &str = "Live Markdown Editing";

/// Larger documents stay plain: each change scans the whole document for
/// its code blocks and tables.
const MAX_LINES: usize = 200_000;

pub fn handles(id: i32) -> bool {
    id == CMD_LIVE_MARKDOWN
}

/// Ctrl+Shift+M: free in Notepad++ (Ctrl+M is Mark).
pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    (id == CMD_LIVE_MARKDOWN)
        .then(|| KeyboardShortcut::new(Modifiers::CTRL | Modifiers::SHIFT, Key::M))
}

/// The setting (View > Live Markdown Editing), kept in config.xml.
#[derive(Debug, Default)]
pub struct Live {
    pub on: bool,
}

pub fn run(app: &mut crate::app::App) {
    app.live_markdown.on = !app.live_markdown.on;
}

pub fn checked(app: &crate::app::App) -> bool {
    app.live_markdown.on
}

/// Before the editor of tab `index` (showing the document of tab
/// `doc_index`) is drawn: what it needs to draw the document rendered, or
/// nothing when it is not Markdown or the setting is off.
pub fn prepare(app: &mut crate::app::App, index: usize, doc_index: usize) {
    let wanted = app.live_markdown.on
        && !app.tabs[index].view.rtl
        && app.tabs[doc_index].doc.len_lines() <= MAX_LINES
        && crate::markdown::is_markdown(app, doc_index);
    if !wanted {
        app.tabs[index].view.live_md = None;
        return;
    }
    let revision = app.tabs[doc_index].doc.revision();
    let fresh = app.tabs[index]
        .view
        .live_md
        .as_ref()
        .is_some_and(|l| l.blocks.revision == revision);
    if !fresh {
        let blocks = Arc::new(Blocks::scan(&app.tabs[doc_index].doc));
        let view = &mut app.tabs[index].view;
        match &mut view.live_md {
            Some(l) => l.blocks = blocks,
            None => {
                view.live_md = Some(LiveView {
                    blocks,
                    hits: Default::default(),
                    base: String::new(),
                    pics: Default::default(),
                    image_rows: Default::default(),
                    pasted: Vec::new(),
                })
            }
        }
    }
    // a picture's path is relative to the note's folder
    let base = crate::md_images::base_uri(app.tabs[doc_index].doc.path.as_deref());
    if let Some(l) = app.tabs[index].view.live_md.as_mut() {
        l.base = base;
    }
}

/// What the editor keeps between frames (`ViewState::live_md`).
#[derive(Clone)]
pub struct LiveView {
    pub blocks: Arc<Blocks>,
    /// The rendered lines drawn last frame, where a click lands.
    pub hits: Arc<Vec<Hit>>,
    /// What a picture's relative path is relative to
    /// (crate::md_images::base_uri).
    pub base: String,
    /// The pictures under their lines, placed this frame (live_images).
    pub pics: Arc<BTreeMap<usize, crate::live_images::LinePics>>,
    /// The rows the pictures take under each line that has some.
    pub image_rows: BTreeMap<usize, usize>,
    /// Pictures pasted into the note, to be saved next to it.
    pub pasted: Vec<Arc<egui::ColorImage>>,
}

impl std::fmt::Debug for LiveView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveView")
            .field("revision", &self.blocks.revision)
            .field("hits", &self.hits.len())
            .finish()
    }
}

/// What each line of a document is, from the lines around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// A line of text over a `===` (1) or `---` (2) line.
    SetextText(u8),
    SetextRule,
    /// The ``` or ~~~ lines around fenced code, and the code.
    FenceOpen,
    FenceClose,
    Code,
    /// The `---` block at the top of the document (YAML).
    FrontMatter,
    TableHeader,
    TableRule,
    TableRow,
}

#[derive(Debug, Default)]
pub struct Blocks {
    pub revision: u64,
    kinds: Vec<Kind>,
    /// The lines that name pictures, and the pictures.
    images: Vec<(usize, Vec<String>)>,
}

impl Blocks {
    pub fn scan(doc: &Document) -> Self {
        let lines: Vec<String> = (0..doc.len_lines()).map(|l| doc.line_text(l)).collect();
        let kinds = kinds_of(&lines);
        let images = lines
            .iter()
            .enumerate()
            .filter(|(l, _)| matches!(kinds[*l], Kind::Text | Kind::TableRow | Kind::TableHeader))
            .map(|(l, text)| (l, crate::live_images::images_of(text)))
            .filter(|(_, pics)| !pics.is_empty())
            .collect();
        Blocks {
            revision: doc.revision(),
            kinds,
            images,
        }
    }

    /// The lines that name pictures, and the pictures each names.
    pub fn images(&self) -> &[(usize, Vec<String>)] {
        &self.images
    }

    pub fn kind(&self, line: usize) -> Kind {
        self.kinds.get(line).copied().unwrap_or(Kind::Text)
    }
}

/// The opening of a code fence: its character and length.
fn fence_of(line: &str) -> Option<(char, usize)> {
    let t = strip_indent(line)?;
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|&x| x == c).count();
    // a backtick fence's info string has no backticks
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then_some((c, n))
}

/// The line without up to 3 leading spaces (None with more: indented).
fn strip_indent(line: &str) -> Option<&str> {
    let n = line.chars().take_while(|&c| c == ' ').count();
    (n <= 3).then(|| &line[n..])
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// `===` or `---` under text.
fn setext_level(line: &str) -> Option<u8> {
    let t = strip_indent(line)?.trim_end();
    let c = t.chars().next()?;
    if !t.chars().all(|x| x == c) {
        return None;
    }
    match c {
        '=' => Some(1),
        '-' => Some(2),
        _ => None,
    }
}

/// `|---|:---:|` and the like.
fn is_table_rule(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') && !t.contains('-') {
        return false;
    }
    let inner = t.trim_start_matches('|').trim_end_matches('|');
    !inner.is_empty()
        && inner.split('|').all(|cell| {
            let c = cell.trim();
            let c = c.strip_prefix(':').unwrap_or(c);
            let c = c.strip_suffix(':').unwrap_or(c);
            !c.is_empty() && c.chars().all(|x| x == '-')
        })
        && t.contains('|')
}

/// Whether a paragraph line could be a setext heading's text: not a list
/// item, quote, heading or other block.
fn plain_paragraph(line: &str) -> bool {
    let Some(t) = strip_indent(line) else {
        return false;
    };
    if t.is_empty() {
        return false;
    }
    let (_, start, _) = block_prefix(&line.chars().collect::<Vec<_>>());
    start.quote_depth == 0
        && start.list.is_none()
        && start.heading == 0
        && !start.rule
        && !t.starts_with('<')
}

fn kinds_of(lines: &[String]) -> Vec<Kind> {
    let mut out = vec![Kind::Text; lines.len()];
    let mut i = 0;
    // front matter
    if lines.first().is_some_and(|l| l.trim_end() == "---") {
        if let Some(end) = lines
            .iter()
            .skip(1)
            .position(|l| matches!(l.trim_end(), "---" | "..."))
        {
            for k in out.iter_mut().take(end + 2) {
                *k = Kind::FrontMatter;
            }
            i = end + 2;
        }
    }
    while i < lines.len() {
        let line = &lines[i];
        if let Some((c, n)) = fence_of(line) {
            out[i] = Kind::FenceOpen;
            let mut j = i + 1;
            while j < lines.len() {
                let closes = strip_indent(&lines[j]).is_some_and(|t| {
                    let t = t.trim_end();
                    t.chars().count() >= n && t.chars().all(|x| x == c)
                });
                if closes {
                    out[j] = Kind::FenceClose;
                    break;
                }
                out[j] = Kind::Code;
                j += 1;
            }
            i = j + 1;
            continue;
        }
        // a table: a header row, the rule under it and the rows after
        if line.contains('|') && lines.get(i + 1).is_some_and(|l| is_table_rule(l)) {
            out[i] = Kind::TableHeader;
            out[i + 1] = Kind::TableRule;
            let mut j = i + 2;
            while j < lines.len() && !is_blank(&lines[j]) && lines[j].contains('|') {
                out[j] = Kind::TableRow;
                j += 1;
            }
            i = j;
            continue;
        }
        if let Some(level) = lines.get(i + 1).and_then(|l| setext_level(l)) {
            let after_text = i == 0 || is_blank(&lines[i - 1]) || out[i - 1] != Kind::Text;
            if after_text && plain_paragraph(line) {
                out[i] = Kind::SetextText(level);
                out[i + 1] = Kind::SetextRule;
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

// ---- rendering a line -----------------------------------------------------

/// How a rendered character is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct St {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Markup left in sight (table pipes, a fence's language).
    pub dim: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ch {
    pub c: char,
    /// The char offset in the line it comes from.
    pub src: usize,
    pub st: St,
}

/// A line as it is drawn while not being edited.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveLine {
    pub chars: Vec<Ch>,
    /// Output char ranges that are links, and their targets.
    pub links: Vec<(usize, usize, String)>,
    /// A task list box: the output chars it is drawn over, the source
    /// offset of the char between its brackets, and whether it is ticked.
    pub task: Option<(usize, usize, usize, bool)>,
    /// Output chars a bullet is drawn on.
    pub bullets: Vec<usize>,
    /// Output chars a quote's bar is drawn on.
    pub bars: Vec<usize>,
    /// 1 to 6 for a heading.
    pub heading: u8,
    /// A horizontal rule across the row.
    pub rule: bool,
    /// On the band of a code block.
    pub code_block: bool,
    /// The rule under a table's header row.
    pub table_rule: bool,
    /// The line is all drawn faded (a ticked task).
    pub done: bool,
}

/// What a line shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Render {
    /// Its source, as usual.
    Source,
    /// Its source, on the band of a code block.
    CodeBand,
    /// Rendered.
    Line(LiveLine),
}

#[derive(Debug, Default, Clone, Copy)]
struct ListItem {
    task: Option<bool>,
}

#[derive(Debug, Default)]
struct Prefix {
    quote_depth: usize,
    list: Option<ListItem>,
    heading: u8,
    rule: bool,
}

/// The block markers at the start of a line: quotes, a list item (with its
/// task box) and a heading's `#`s, as output chars, and where the inline
/// content starts.
fn block_prefix(chars: &[char]) -> (LiveLine, Prefix, usize) {
    let mut out = LiveLine::default();
    let mut p = Prefix::default();
    let mut i = 0;
    let spaces = |from: usize| chars[from..].iter().take_while(|&&c| c == ' ').count();
    let push = |out: &mut LiveLine, c: char, src: usize| {
        out.chars.push(Ch {
            c,
            src,
            st: St::default(),
        })
    };
    // a thematic break: three or more of - * _ and spaces alone
    {
        let t: Vec<char> = chars.iter().copied().filter(|c| *c != ' ').collect();
        if spaces(0) <= 3
            && t.len() >= 3
            && matches!(t[0], '-' | '*' | '_')
            && t.iter().all(|&c| c == t[0])
        {
            p.rule = true;
            out.rule = true;
            return (out, p, 0);
        }
    }
    for _ in 0..8 {
        let n = spaces(i);
        if n > 3 && p.list.is_none() && p.quote_depth == 0 {
            break;
        }
        let at = i + n;
        match chars.get(at) {
            Some('>') => {
                for k in i..at {
                    push(&mut out, ' ', k);
                }
                out.bars.push(out.chars.len());
                push(&mut out, ' ', at);
                i = at + 1;
                if chars.get(i) == Some(&' ') {
                    push(&mut out, ' ', i);
                    i += 1;
                }
                p.quote_depth += 1;
                continue;
            }
            Some('-' | '*' | '+') if matches!(chars.get(at + 1), Some(' ') | None) => {
                for k in i..at {
                    push(&mut out, ' ', k);
                }
                out.bullets.push(out.chars.len());
                push(&mut out, ' ', at);
                i = at + 1;
            }
            Some(c) if c.is_ascii_digit() => {
                let digits = chars[at..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                let after = at + digits;
                if digits > 9
                    || !matches!(chars.get(after), Some('.' | ')'))
                    || !matches!(chars.get(after + 1), Some(' ') | None)
                {
                    break;
                }
                for (k, &c) in chars.iter().enumerate().take(after + 1).skip(i) {
                    push(&mut out, c, k);
                }
                i = after + 1;
            }
            _ => break,
        }
        // the item's space, then a task box
        let mut item = ListItem::default();
        if chars.get(i) == Some(&' ') {
            push(&mut out, ' ', i);
            i += 1;
            if chars.get(i) == Some(&'[')
                && matches!(chars.get(i + 1), Some(' ' | 'x' | 'X'))
                && chars.get(i + 2) == Some(&']')
                && matches!(chars.get(i + 3), Some(' ') | None)
            {
                let ticked = chars[i + 1] != ' ';
                item.task = Some(ticked);
                let first = out.chars.len();
                for k in i..i + 3 {
                    push(&mut out, ' ', k);
                }
                out.task = Some((first, first + 3, i + 1, ticked));
                // the box takes the bullet's place
                if out.bullets.last() == Some(&(first - 2)) {
                    out.bullets.pop();
                }
                out.done = ticked;
                i += 3;
            }
        }
        p.list = Some(item);
    }
    // an ATX heading
    let n = spaces(i);
    if n <= 3 || p.quote_depth > 0 || p.list.is_some() {
        let at = i + n;
        let hashes = chars[at.min(chars.len())..]
            .iter()
            .take_while(|&&c| c == '#')
            .count();
        if (1..=6).contains(&hashes) && matches!(chars.get(at + hashes), Some(' ') | None) {
            p.heading = hashes as u8;
            out.heading = p.heading;
            // the spaces before the #s stay for quotes and lists
            if p.quote_depth > 0 || p.list.is_some() {
                for k in i..at {
                    push(&mut out, ' ', k);
                }
            }
            i = at + hashes;
            i += spaces(i);
        }
    }
    (out, p, i)
}

/// What line `text` (of kind `kind`) shows when no caret is on it.
pub fn render(kind: Kind, text: &str) -> Render {
    let chars: Vec<char> = text.chars().collect();
    match kind {
        Kind::Code | Kind::FrontMatter => Render::CodeBand,
        Kind::FenceOpen => {
            // the language, faded, on the band
            let lead = chars.iter().take_while(|&&c| c == ' ').count();
            let marks = chars[lead..]
                .iter()
                .take_while(|&&c| c == '`' || c == '~')
                .count();
            let mut out = LiveLine {
                code_block: true,
                ..Default::default()
            };
            let info = lead + marks;
            for (k, &c) in chars.iter().enumerate().skip(info) {
                out.chars.push(Ch {
                    c,
                    src: k,
                    st: St {
                        dim: true,
                        ..Default::default()
                    },
                });
            }
            Render::Line(out)
        }
        Kind::FenceClose => Render::Line(LiveLine {
            code_block: true,
            ..Default::default()
        }),
        Kind::SetextRule => Render::Line(LiveLine::default()),
        Kind::TableRule => Render::Line(LiveLine {
            table_rule: true,
            ..Default::default()
        }),
        Kind::TableHeader | Kind::TableRow => {
            let mut out = LiveLine::default();
            let base = St {
                bold: kind == Kind::TableHeader,
                ..Default::default()
            };
            inline(&chars, 0, base, &mut out);
            for ch in &mut out.chars {
                if ch.c == '|' && !ch.st.code {
                    ch.st.dim = true;
                    ch.st.bold = false;
                }
            }
            non_empty(out, &chars)
        }
        Kind::SetextText(level) => {
            let mut out = LiveLine {
                heading: level,
                ..Default::default()
            };
            let lead = chars.iter().take_while(|&&c| c == ' ').count();
            inline(&chars, lead, St::default(), &mut out);
            non_empty(out, &chars)
        }
        Kind::Text => {
            if chars.iter().all(|c| c.is_whitespace()) {
                return Render::Source;
            }
            let (mut out, p, start) = block_prefix(&chars);
            if p.rule {
                return Render::Line(out);
            }
            let mut end = chars.len();
            if p.heading > 0 {
                // a closing sequence of #s
                while end > start && chars[end - 1] == ' ' {
                    end -= 1;
                }
                let hashes = chars[start..end]
                    .iter()
                    .rev()
                    .take_while(|&&c| c == '#')
                    .count();
                if hashes > 0 && (end - hashes == start || chars[end - hashes - 1] == ' ') {
                    end -= hashes;
                }
            }
            // the content keeps the spaces before it (indented text)
            let lead = chars[start..end].iter().take_while(|&&c| c == ' ').count();
            for k in start..start + lead {
                out.chars.push(Ch {
                    c: ' ',
                    src: k,
                    st: St::default(),
                });
            }
            let prefix_len = out.chars.len();
            inline(&chars[..end], start + lead, St::default(), &mut out);
            if out.chars.len() == prefix_len && end > start + lead && p.heading == 0 {
                // nothing came out of text that is there (a link
                // definition, an HTML comment): the source
                return Render::Source;
            }
            Render::Line(out)
        }
    }
}

fn non_empty(out: LiveLine, chars: &[char]) -> Render {
    if out.chars.is_empty() && chars.iter().any(|c| !c.is_whitespace()) {
        Render::Source
    } else {
        Render::Line(out)
    }
}

/// The inline Markdown of `chars[from..]` (emphasis, code, links...) as
/// output chars, after those in `out`.
fn inline(chars: &[char], from: usize, base: St, out: &mut LiveLine) {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let content: String = chars[from..].iter().collect();
    // byte offset in `content` -> char offset in the line
    let mut char_at = vec![0usize; content.len() + 1];
    {
        let mut b = 0;
        for (k, c) in chars[from..].iter().enumerate() {
            for x in 0..c.len_utf8() {
                char_at[b + x] = from + k;
            }
            b += c.len_utf8();
        }
        char_at[b] = chars.len();
    }
    let mut st = base;
    let (mut bold, mut italic, mut strike) = (0, 0, 0);
    let mut link_stack: Vec<(usize, String)> = Vec::new();
    let first_out = out.chars.len();
    let push_str =
        |out: &mut LiveLine, s: &str, src_byte: Option<usize>, fallback: usize, st: St| {
            let mut b = src_byte;
            for c in s.chars() {
                let src = b.map_or(fallback, |b| char_at[b.min(content.len())]);
                out.chars.push(Ch { c, src, st });
                if let Some(x) = &mut b {
                    *x += c.len_utf8();
                }
            }
        };
    let parser = Parser::new_ext(&content, Options::ENABLE_STRIKETHROUGH);
    for (event, range) in parser.into_offset_iter() {
        let slice = &content[range.clone()];
        let place = |t: &str| -> Option<usize> {
            if slice == t {
                Some(range.start)
            } else {
                slice.find(t).map(|k| range.start + k)
            }
        };
        match event {
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::Strikethrough) => strike += 1,
            Event::End(TagEnd::Strikethrough) => strike -= 1,
            Event::Start(Tag::Link { dest_url, .. })
            | Event::Start(Tag::Image { dest_url, .. }) => {
                link_stack.push((out.chars.len(), dest_url.to_string()));
            }
            Event::End(TagEnd::Link) | Event::End(TagEnd::Image) => {
                if let Some((start, url)) = link_stack.pop() {
                    if out.chars.len() > start {
                        out.links.push((start, out.chars.len(), url));
                    }
                }
            }
            Event::Text(t) => {
                st.bold = base.bold || bold > 0;
                st.italic = base.italic || italic > 0;
                st.strike = base.strike || strike > 0;
                st.link = !link_stack.is_empty();
                let at = place(&t);
                push_str(out, &t, at, char_at[range.start], st);
            }
            Event::Code(t) => {
                let s = St {
                    code: true,
                    link: !link_stack.is_empty(),
                    ..St::default()
                };
                let at = place(&t);
                push_str(out, &t, at, char_at[range.start], s);
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                let s = St { dim: true, ..base };
                let at = place(&t);
                push_str(out, t.trim_end_matches('\n'), at, char_at[range.start], s);
            }
            Event::FootnoteReference(label) => {
                let s = St { link: true, ..base };
                push_str(out, &format!("[^{label}]"), None, char_at[range.start], s);
            }
            _ => {}
        }
    }
    // a heading's or paragraph's trailing spaces are dropped; URLs that are
    // not Markdown links still read as links
    let text: Vec<char> = out.chars[first_out..].iter().map(|c| c.c).collect();
    for (a, b) in crate::links::find(&text) {
        let (a, b) = (a + first_out, b + first_out);
        if out.chars[a..b].iter().any(|c| c.st.link || c.st.code) {
            continue;
        }
        let url: String = out.chars[a..b].iter().map(|c| c.c).collect();
        for c in &mut out.chars[a..b] {
            c.st.link = true;
        }
        out.links.push((a, b, url));
    }
}

// ---- drawing --------------------------------------------------------------

/// A rendered line drawn last frame: where it is (from the text area's
/// origin) and how its output chars map to the document.
#[derive(Debug, Clone)]
pub struct Hit {
    pub revision: u64,
    pub line_start: usize,
    pub line_len: usize,
    /// The line's rows, from the origin.
    pub rect: Rect,
    /// Where the galley is drawn, from the origin.
    pub at: egui::Vec2,
    pub galley: Arc<egui::Galley>,
    pub src: Vec<usize>,
    pub links: Vec<(usize, usize, String)>,
    /// The task box (from the origin) and the char to change.
    pub task: Option<(Rect, usize, bool)>,
}

/// What a click on a rendered line does.
pub enum Click {
    Link(String),
    /// Tick or untick the task box: the document char to replace.
    Task(usize, bool),
}

fn hit_at<'a>(hits: &'a [Hit], doc: &Document, rel: egui::Pos2) -> Option<&'a Hit> {
    hits.iter()
        .find(|h| h.revision == doc.revision() && h.rect.contains(rel))
}

/// The document position under `rel` (a point from the text area's
/// origin), when it is over a line drawn rendered.
pub fn pos_at(hits: &[Hit], doc: &Document, rel: egui::Pos2) -> Option<usize> {
    let h = hit_at(hits, doc, rel)?;
    let i = h.galley.cursor_from_pos((rel - h.at).to_vec2()).index.0;
    let col = h.src.get(i).copied().unwrap_or(h.line_len).min(h.line_len);
    Some(h.line_start + col)
}

/// The link or task box under `rel` on a rendered line.
pub fn click_at(hits: &[Hit], doc: &Document, rel: egui::Pos2, ctrl: bool) -> Option<Click> {
    let h = hit_at(hits, doc, rel)?;
    if let Some((r, pos, ticked)) = &h.task {
        if r.expand(2.0).contains(rel) {
            return Some(Click::Task(*pos, *ticked));
        }
    }
    if !ctrl {
        return None;
    }
    let local = (rel - h.at).to_vec2();
    let i = h.galley.cursor_from_pos(local).index.0;
    // the char under the pointer, not the nearest gap between two
    let under = |k: usize| {
        let a = h.galley.pos_from_cursor(CCursor::new(k));
        let b = h.galley.pos_from_cursor(CCursor::new(k + 1));
        a.min.y <= local.y && local.y <= a.max.y && a.min.x <= local.x && local.x <= b.min.x
    };
    let k = [i.saturating_sub(1), i].into_iter().find(|&k| under(k))?;
    h.links
        .iter()
        .find(|(a, b, _)| *a <= k && k < *b)
        .map(|(_, _, url)| Click::Link(url.clone()))
}

/// Whether the pointer at `rel` is over a task box or (with Ctrl) a link.
pub fn hover_clickable(hits: &[Hit], doc: &Document, rel: egui::Pos2, ctrl: bool) -> bool {
    click_at(hits, doc, rel, ctrl).is_some()
}

/// Ticks or unticks a task box.
pub fn toggle_task(doc: &mut Document, pos: usize, ticked: bool) {
    doc.replace_range(pos, pos + 1, if ticked { " " } else { "x" });
}

/// The look of the editor a rendered line is drawn in.
pub struct Look<'a> {
    pub painter: &'a Painter,
    pub origin: egui::Pos2,
    /// The left of the text and the top of the line's first row.
    pub x: f32,
    pub y: f32,
    pub rows: usize,
    pub row_h: f32,
    pub char_w: f32,
    pub font: &'a FontId,
    pub fg: Color32,
    pub bg: Color32,
    /// The width rows wrap at (View > Word wrap).
    pub wrap: Option<f32>,
    /// The right of the text area.
    pub right: f32,
    /// Highlights in the line (Mark, Smart Highlighting): source char
    /// ranges and colours.
    pub marks: &'a [(usize, usize, Color32)],
}

fn dark(bg: Color32) -> bool {
    (bg.r() as u32 * 3 + bg.g() as u32 * 6 + bg.b() as u32) / 10 < 128
}

pub fn link_colour(bg: Color32) -> Color32 {
    if dark(bg) {
        Color32::from_rgb(0x4D, 0xA3, 0xFF)
    } else {
        Color32::from_rgb(0x00, 0x5C, 0xC5)
    }
}

/// The band behind fenced code and its fences.
pub fn code_band(fg: Color32, bg: Color32) -> Color32 {
    let t = if dark(bg) { 0.07 } else { 0.05 };
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(
        mix(bg.r(), fg.r()),
        mix(bg.g(), fg.g()),
        mix(bg.b(), fg.b()),
    )
}

/// The band of a code line drawn as its source.
pub fn paint_band(look: &Look, rows: usize) {
    let r = Rect::from_min_max(
        pos2(look.x - 4.0, look.y),
        pos2(look.right, look.y + rows as f32 * look.row_h),
    );
    look.painter
        .rect_filled(r, 0.0, code_band(look.fg, look.bg));
}

/// Draws `line` (a line of the document, starting at
/// `line_start`) and says where it went.
pub fn paint(
    look: &Look,
    line: &LiveLine,
    doc: &Document,
    line_start: usize,
    line_len: usize,
) -> Hit {
    let p = look.painter;
    let rows_h = look.rows as f32 * look.row_h;
    let area = Rect::from_min_max(pos2(look.x, look.y), pos2(look.right, look.y + rows_h));
    if line.code_block {
        paint_band(look, look.rows);
    }
    let scale = match line.heading {
        1 => 1.35,
        2 => 1.2,
        3 => 1.1,
        _ => 1.0,
    };
    let base_font = FontId::new(look.font.size * scale, look.font.family.clone());
    let bold_font = crate::editor_font::bold_of(&base_font);
    let fake_bold = bold_font == base_font;
    let link = link_colour(look.bg);
    let faded = look.fg.gamma_multiply(0.5);
    let code_bg = code_band(look.fg, look.bg);
    let fg = if line.done { faded } else { look.fg };
    let format = |st: St, only_bold: bool| {
        let bold = st.bold || line.heading > 0;
        let mut colour = if st.link {
            link
        } else if st.dim {
            faded
        } else {
            fg
        };
        if only_bold && !bold {
            colour = Color32::TRANSPARENT;
        }
        let font = if bold && !fake_bold {
            bold_font.clone()
        } else {
            base_font.clone()
        };
        let mut f = TextFormat::simple(font, colour);
        f.italics = st.italic;
        if st.link {
            f.underline = Stroke::new(1.0, colour);
        }
        if st.strike {
            f.strikethrough = Stroke::new(1.0, colour);
        }
        if st.code && !only_bold {
            f.background = code_bg;
        }
        if scale == 1.0 {
            f.line_height = Some(look.row_h);
        }
        f.valign = egui::Align::Center;
        f
    };
    let job_of = |only_bold: bool| {
        let mut job = LayoutJob::default();
        let mut text = String::new();
        let mut cur: Option<St> = None;
        for ch in &line.chars {
            if cur != Some(ch.st) {
                if let Some(st) = cur {
                    job.append(&text, 0.0, format(st, only_bold));
                    text.clear();
                }
                cur = Some(ch.st);
            }
            text.push(ch.c);
        }
        if let Some(st) = cur {
            job.append(&text, 0.0, format(st, only_bold));
        }
        if let Some(w) = look.wrap {
            job.wrap.max_width = w;
        }
        job
    };
    let galley = p.layout_job(job_of(false));
    // a heading taller than a row sits centred on its first row
    let first_row_h = galley.rows.first().map_or(look.row_h, |r| r.height());
    let at = pos2(look.x, look.y + ((look.row_h - first_row_h) / 2.0).min(0.0));
    let clip = p.with_clip_rect(p.clip_rect().intersect(area.expand2(vec2(0.0, 4.0))));
    // highlights first, under the text
    for &(a, b, colour) in look.marks {
        let mut k = 0;
        while k < line.chars.len() {
            if line.chars[k].src >= a && line.chars[k].src < b {
                let s = k;
                while k < line.chars.len() && line.chars[k].src >= a && line.chars[k].src < b {
                    k += 1;
                }
                let r0 = galley.pos_from_cursor(CCursor::new(s));
                let r1 = galley.pos_from_cursor(CCursor::new(k));
                if (r0.min.y - r1.min.y).abs() < 1.0 {
                    let r = Rect::from_min_max(
                        at + vec2(r0.min.x, r0.min.y),
                        at + vec2(r1.min.x, r0.max.y),
                    );
                    clip.rect_filled(r, 2.0, colour);
                }
            } else {
                k += 1;
            }
        }
    }
    let has_bold = fake_bold && line.chars.iter().any(|c| c.st.bold || line.heading > 0);
    clip.galley(at, galley.clone(), fg);
    if has_bold {
        // the built-in font has no bold: the bold text again, a little
        // to the right
        let over = p.layout_job(job_of(true));
        clip.galley(at + vec2(0.7, 0.0), over, fg);
    }
    let char_rect = |k: usize| {
        let a = galley.pos_from_cursor(CCursor::new(k));
        let b = galley.pos_from_cursor(CCursor::new(k + 1));
        Rect::from_min_max(
            at + a.min.to_vec2(),
            at + vec2(b.min.x.max(a.min.x), a.max.y),
        )
    };
    for &k in &line.bullets {
        let r = char_rect(k);
        let radius = (look.row_h * 0.14).clamp(2.0, 3.5);
        clip.circle_filled(r.center(), radius, fg);
    }
    let bar = look.fg.gamma_multiply(0.35);
    for &k in &line.bars {
        let r = char_rect(k);
        let x = r.center().x.round();
        clip.rect_filled(
            Rect::from_min_max(pos2(x - 1.5, look.y), pos2(x + 1.5, look.y + rows_h)),
            0.0,
            bar,
        );
    }
    let mut task = None;
    if let Some((a, b, src, ticked)) = line.task {
        let span = char_rect(a).union(char_rect(b - 1));
        let side = (look.row_h * 0.62).round().max(8.0);
        let r = Rect::from_center_size(span.center(), vec2(side, side));
        if ticked {
            clip.rect_filled(r, 2.0, link);
            let tick = [
                pos2(r.left() + side * 0.22, r.center().y),
                pos2(r.left() + side * 0.42, r.bottom() - side * 0.25),
                pos2(r.right() - side * 0.2, r.top() + side * 0.25),
            ];
            clip.line(tick.to_vec(), Stroke::new(1.6, look.bg));
        } else {
            clip.rect_stroke(r, 2.0, Stroke::new(1.2, faded), egui::StrokeKind::Inside);
        }
        task = Some((
            r.translate(-look.origin.to_vec2()),
            line_start + src,
            ticked,
        ));
    }
    let rule = look.fg.gamma_multiply(0.3);
    if line.rule {
        let y = (look.y + look.row_h / 2.0).round() + 0.5;
        clip.hline(look.x..=look.right - 8.0, y, Stroke::new(1.0, rule));
    }
    if line.table_rule {
        let y = (look.y + look.row_h / 2.0).round() + 0.5;
        let w = (line_len as f32 * look.char_w).max(look.char_w * 8.0);
        clip.hline(look.x..=look.x + w, y, Stroke::new(1.0, rule));
    }
    if matches!(line.heading, 1 | 2) {
        // the rule under the larger headings, as GitHub draws them
        let y = (look.y + rows_h).round() - 0.5;
        clip.hline(look.x..=look.right - 8.0, y, Stroke::new(1.0, rule));
    }
    Hit {
        revision: doc.revision(),
        line_start,
        line_len,
        rect: area.translate(-look.origin.to_vec2()),
        at: at - look.origin,
        galley,
        src: line.chars.iter().map(|c| c.src).collect(),
        links: line.links.clone(),
        task,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(kind: Kind, text: &str) -> String {
        match render(kind, text) {
            Render::Line(l) => l.chars.iter().map(|c| c.c).collect(),
            Render::Source => format!("<source>{text}"),
            Render::CodeBand => format!("<code>{text}"),
        }
    }

    fn line(text: &str) -> LiveLine {
        match render(Kind::Text, text) {
            Render::Line(l) => l,
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn headings_lose_their_hashes() {
        let l = line("## Title ##");
        assert_eq!(l.heading, 2);
        assert_eq!(l.chars.iter().map(|c| c.c).collect::<String>(), "Title");
        // each char maps back to its place in the line
        assert_eq!(l.chars[0].src, 3);
        assert_eq!(shown(Kind::Text, "#hashtag"), "#hashtag");
        assert_eq!(line("#").heading, 1);
    }

    #[test]
    fn emphasis_code_and_links() {
        let l = line("a **bold** _it_ `x` [link](http://e.com) ~~no~~");
        let text: String = l.chars.iter().map(|c| c.c).collect();
        assert_eq!(text, "a bold it x link no");
        let at = |s: &str| text.find(s).unwrap();
        assert!(l.chars[at("bold")].st.bold);
        assert_eq!(l.chars[at("bold")].src, 4);
        assert!(l.chars[at("it")].st.italic);
        assert!(l.chars[at("x")].st.code);
        assert_eq!(l.chars[at("x")].src, 17);
        assert!(l.chars[at("link")].st.link);
        assert!(l.chars[at("no")].st.strike);
        assert_eq!(l.links.len(), 1);
        assert_eq!(l.links[0].2, "http://e.com");
    }

    #[test]
    fn bare_urls_are_links() {
        let l = line("see https://example.com/x for more");
        assert_eq!(l.links.len(), 1);
        assert_eq!(l.links[0].2, "https://example.com/x");
    }

    #[test]
    fn lists_tasks_and_quotes() {
        let l = line("  - [x] done");
        assert!(l.bullets.is_empty());
        assert_eq!(line("  - item").bullets, vec![2]);
        let (a, b, src, ticked) = l.task.unwrap();
        assert_eq!((b - a, src, ticked), (3, 5, true));
        assert!(l.done);
        assert_eq!(
            l.chars.iter().map(|c| c.c).collect::<String>(),
            "        done"
        );
        let q = line("> > quoted *text*");
        assert_eq!(q.bars, vec![0, 2]);
        assert!(q.chars.iter().any(|c| c.c == 't' && c.st.italic));
        let o = line("12. twelve");
        assert_eq!(
            o.chars.iter().map(|c| c.c).collect::<String>(),
            "12. twelve"
        );
        let h = line("- # heading in a list");
        assert_eq!(h.heading, 1);
    }

    #[test]
    fn rules_and_plain_lines() {
        assert!(line("***").rule);
        assert!(line(" - - -").rule);
        assert_eq!(render(Kind::Text, "   "), Render::Source);
        // a link definition shows nothing rendered: its source stays
        assert_eq!(
            shown(Kind::Text, "[ref]: http://e.com"),
            "<source>[ref]: http://e.com"
        );
        assert_eq!(shown(Kind::Text, "1 * 2 * 3"), "1 * 2 * 3");
        assert_eq!(shown(Kind::Text, "a \\*b\\*"), "a *b*");
        assert_eq!(shown(Kind::Text, "AT&amp;T"), "AT&T");
    }

    #[test]
    fn blocks_of_a_document() {
        let text = "---\ntitle: x\n---\n# H\n\nTitle\n=====\n\n```rust\nfn x() {}\n# not a heading\n```\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n\npara\n---\n";
        let lines: Vec<String> = text.lines().map(String::from).collect();
        let k = kinds_of(&lines);
        use Kind::*;
        assert_eq!(
            k,
            vec![
                FrontMatter,
                FrontMatter,
                FrontMatter,
                Text,
                Text,
                SetextText(1),
                SetextRule,
                Text,
                FenceOpen,
                Code,
                Code,
                FenceClose,
                Text,
                TableHeader,
                TableRule,
                TableRow,
                Text,
                SetextText(2),
                SetextRule
            ]
        );
        // a list item over --- is not a heading
        let lines: Vec<String> = ["- item", "---"].iter().map(|s| s.to_string()).collect();
        assert_eq!(kinds_of(&lines), vec![Text, Text]);
    }

    #[test]
    fn tables_fade_their_pipes() {
        let Render::Line(l) = render(Kind::TableHeader, "| **a** | b |") else {
            panic!()
        };
        assert!(l.chars.iter().filter(|c| c.c == '|').all(|c| c.st.dim));
        assert!(l.chars.iter().filter(|c| c.c == 'b').all(|c| c.st.bold));
        assert_eq!(render(Kind::Code, "x"), Render::CodeBand);
    }

    #[test]
    fn paints_and_maps_clicks() {
        let ctx = egui::Context::default();
        let mut doc = Document::new();
        doc.set_text("x\n- [ ] **task** [l](http://e.com)\n");
        let Render::Line(l) = render(Kind::Text, &doc.line_text(1)) else {
            panic!()
        };
        let mut hit = None;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let painter = ui.painter().clone();
            let font = FontId::monospace(13.0);
            let look = Look {
                painter: &painter,
                origin: pos2(0.0, 0.0),
                x: 40.0,
                y: 20.0,
                rows: 1,
                row_h: 16.0,
                char_w: 8.0,
                font: &font,
                fg: Color32::BLACK,
                bg: Color32::WHITE,
                wrap: None,
                right: 600.0,
                marks: &[(8, 12, Color32::YELLOW)],
            };
            let len = doc.line_text(1).chars().count();
            hit = Some(paint(&look, &l, &doc, doc.line_start(1), len));
        });
        out.textures_delta.clear();
        let hit = hit.unwrap();
        let hits = vec![hit];
        // the task box ticks
        let (r, _, _) = hits[0].task.unwrap();
        match click_at(&hits, &doc, r.center(), false) {
            Some(Click::Task(pos, false)) => toggle_task(&mut doc, pos, false),
            _ => panic!("no task box"),
        }
        assert_eq!(doc.line_text(1), "- [x] **task** [l](http://e.com)");
        // an old frame's hits no longer count
        assert!(pos_at(&hits, &doc, r.center()).is_none());
        // a click past the end lands at the end of the line
        let mut fresh = hits[0].clone();
        fresh.revision = doc.revision();
        let end = pos_at(&[fresh.clone()], &doc, pos2(590.0, 28.0)).unwrap();
        assert_eq!(end, doc.line_start(1) + doc.line_text(1).chars().count());
        // Ctrl+click on the link's text opens it
        let k = fresh.src.iter().position(|&s| s == 16).unwrap();
        let c = fresh.galley.pos_from_cursor(CCursor::new(k));
        let p = (fresh.at + c.center().to_vec2() + vec2(2.0, 0.0)).to_pos2();
        assert!(
            matches!(click_at(&[fresh.clone()], &doc, p, true), Some(Click::Link(u)) if u == "http://e.com")
        );
        assert!(click_at(&[fresh], &doc, p, false).is_none());
    }
}
