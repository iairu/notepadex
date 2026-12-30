//! Beyond Notepad++: the links of notes follow a file or folder that is
//! renamed or moved, as in Obsidian.
//!
//! Every link that went to a file before the move goes to the same file
//! after it: links to what was moved, the relative links of a moved note,
//! and links to another file that a new name or place would take over. A
//! link that still goes there stays as it is, and one that went nowhere
//! too. Links keep the way they are written: `[[Name]]` stays a name (with
//! as much of its folder as it needs), headings and shown text stay, and
//! `[text](../folder/Name.md)` stays a path from the note.
//!
//! The files are listed after the move. How things were before is worked
//! out from that, so nothing has to be read ahead of a move.
//!
//! Which links change is shown first, and changed and undone by
//! crate::replace_files.

use crate::wiki::{self, Resolver, Target, WikiLink};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// A replacement in the text of a file: bytes, and what comes there.
type Edit = (Range<usize>, String);

/// A file or folder that was moved: from where, to where. The paths are
/// spelled as those of tabs.
pub type Move = (PathBuf, PathBuf);

/// Where `path` is after `from` was moved to `to`; none when it was not in
/// `from`.
pub fn moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

/// The path a tab had for `path`, which is no longer there.
pub fn before(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) if !dir.as_os_str().is_empty() => wiki::tab_path(dir).join(name),
        _ => path.to_path_buf(),
    }
}

/// Whether links are read from the file: a note or a canvas.
fn has_links(path: &Path) -> bool {
    wiki::is_note_path(path) || is_canvas(path)
}

fn is_canvas(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("canvas"))
}

/// The files before and after the moves.
struct Known {
    old: Resolver,
    new: Resolver,
}

/// Moves whose links are to follow.
pub struct Links {
    /// In the order they were made.
    pub moves: Vec<Move>,
    roots: Vec<PathBuf>,
    real_roots: Vec<PathBuf>,
    known: OnceLock<Known>,
}

impl Links {
    pub fn new(moves: Vec<Move>, folders: &[PathBuf]) -> Links {
        // the notes of a server are not read
        let roots: Vec<PathBuf> = folders
            .iter()
            .filter(|r| nex_core::ssh::locate(r).is_none())
            .cloned()
            .collect();
        Links {
            moves,
            real_roots: roots.iter().map(|r| wiki::tab_path(r)).collect(),
            roots,
            known: OnceLock::new(),
        }
    }

    /// Lists the files of the folders and the open documents: which of them
    /// may have links.
    pub fn list(&self, open: &[PathBuf]) -> Vec<PathBuf> {
        let files = wiki::files_of(&self.roots, &self.real_roots);
        self.know(files.into_iter().map(|f| f.path).collect(), open)
    }

    fn know(&self, mut files: Vec<PathBuf>, open: &[PathBuf]) -> Vec<PathBuf> {
        let listed: std::collections::HashSet<&PathBuf> = files.iter().collect();
        let more: Vec<PathBuf> = open
            .iter()
            .filter(|p| !listed.contains(p))
            .cloned()
            .collect();
        files.extend(more);
        let target = |path: PathBuf| Target {
            rel: self.rel(&path),
            path,
        };
        // what was moved out of the folders was in them
        let gone = self.moves.iter().map(|(_, to)| to);
        let old = files.iter().chain(gone).map(|p| target(self.back(p)));
        let known = Known {
            old: Resolver::new(old.collect()),
            new: Resolver::new(files.iter().cloned().map(target).collect()),
        };
        let _ = self.known.set(known);
        files.retain(|p| has_links(p));
        files
    }

    /// What the window says of them.
    pub fn title(&self) -> String {
        let name = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let [(from, to)] = &self.moves[..] else {
            return format!("{} renamed or moved files", self.moves.len());
        };
        if from.parent() == to.parent() {
            format!("\"{}\", now \"{}\"", name(from), name(to))
        } else {
            let dir = to.parent().map(|d| self.rel(d)).unwrap_or_default();
            let place = if dir.is_empty() {
                crate::native_lang::ui("the top folder").into_owned()
            } else {
                format!("\"{dir}\"")
            };
            crate::said!("\"{}\", now in {place}", name(from))
        }
    }

    /// Its path from the folder it is in ("notes/a.md"), else its name.
    fn rel(&self, path: &Path) -> String {
        for (root, real) in self.roots.iter().zip(&self.real_roots) {
            if let Ok(rest) = path.strip_prefix(real) {
                let rest = rest.to_string_lossy().replace('\\', "/");
                return match root.file_name() {
                    Some(n) if self.roots.len() > 1 => {
                        format!("{}/{rest}", n.to_string_lossy())
                    }
                    _ => rest,
                };
            }
        }
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Where the file that was at `path` is now.
    fn forward(&self, path: &Path) -> PathBuf {
        self.moves.iter().fold(path.to_path_buf(), |p, (from, to)| {
            moved_path(&p, from, to).unwrap_or(p)
        })
    }

    /// Where the file at `path` was.
    fn back(&self, path: &Path) -> PathBuf {
        let undo = |p: PathBuf, (from, to): &Move| moved_path(&p, to, from).unwrap_or(p);
        self.moves.iter().rev().fold(path.to_path_buf(), undo)
    }

    /// Whether there was a file or folder at `path`, listed or not.
    fn was_there(&self, known: &Known, path: &Path) -> bool {
        known.old.has(path) || {
            let now = self.forward(path);
            self.back(&now) == path && nex_core::fs::exists(&now)
        }
    }

    /// The changes to the links in `text`, the file at `path`.
    pub fn edits(&self, path: &Path, text: &str) -> Vec<Edit> {
        let Some(known) = self.known.get() else {
            return Vec::new();
        };
        let here = Here {
            links: self,
            known,
            was: self.back(path),
            path,
        };
        if is_canvas(path) {
            here.canvas(text)
        } else {
            here.note(text)
        }
    }
}

/// The file whose links are looked at.
struct Here<'a> {
    links: &'a Links,
    known: &'a Known,
    was: PathBuf,
    path: &'a Path,
}

impl Here<'_> {
    fn note(&self, text: &str) -> Vec<Edit> {
        let mut out: Vec<Edit> = Vec::new();
        if !text.contains("[[") && !text.contains("](") && !text.contains("]:") {
            return out;
        }
        wiki::each_line(text, |_, at, raw| {
            let mut links = wiki::links_of(raw);
            links.extend(definition(raw).map(|l| (l, true)));
            for (l, path) in links {
                let edit = if path {
                    self.path_link(&l, raw).map(|new| (l.name.clone(), new))
                } else {
                    self.wiki_link(&l, raw)
                };
                let Some((chars, new)) = edit else { continue };
                let byte = |n: usize| at + raw.char_indices().nth(n).map_or(raw.len(), |(i, _)| i);
                out.push((byte(chars.start)..byte(chars.end), new));
            }
        });
        out.sort_by_key(|(r, _)| r.start);
        // (a link in the text of another)
        let mut end = 0;
        out.retain(|(r, _)| {
            let apart = r.start >= end;
            if apart {
                end = r.end;
            }
            apart
        });
        out
    }

    /// `[[Name]]`: the chars of the line to replace, and with what.
    fn wiki_link(&self, l: &WikiLink, raw: &str) -> Option<(Range<usize>, String)> {
        let Known { old, new } = self.known;
        let was = old.resolve(&l.target, Some(&self.was))?;
        let goal = self.links.forward(&was.path);
        let goes = |name: &str| {
            new.resolve(name, Some(self.path))
                .is_some_and(|t| t.path == goal)
        };
        // out of the folders: no name leads there
        if goes(&l.target) || !new.has(&goal) {
            return None;
        }
        let rel = self.links.rel(&goal);
        let written = wiki::normalize(&l.target);
        let ext = wiki::ext_of(&rel).filter(|e| wiki::NOTE_EXTS.contains(&e.as_str()));
        let bare = match &ext {
            Some(e) if wiki::ext_of(&written) != wiki::ext_of(&was.rel) => {
                rel[..rel.len() - e.len() - 1].to_string()
            }
            _ => rel.clone(),
        };
        // a name of the link's own can be in the way ("a#b", "a]]b")
        let fits = |name: &str| {
            let chars: Vec<char> = format!("[[{name}]]").chars().collect();
            matches!(&wiki::parse_line(&chars)[..], [one] if one.target == name && one.heading.is_none())
        };
        let depth = written.split('/').count();
        let whole = depth > 1 && depth == was.rel.split('/').count();
        for name in [&bare, &rel] {
            let parts: Vec<&str> = name.split('/').collect();
            let first = if whole { parts.len() } else { depth };
            // as many folders as it had, else more
            for n in first.min(parts.len())..=parts.len() {
                let tail = parts[parts.len() - n..].join("/");
                if fits(&tail) && goes(&tail) {
                    return Some((l.name.clone(), tail));
                }
            }
        }
        // a name that no [[link]] can have: a Markdown link
        let whole: Vec<char> = raw.chars().take(l.end).skip(l.start).collect();
        let whole: String = whole.into_iter().collect();
        let shown = match whole.split_once('|') {
            Some((_, s)) => s.trim_end_matches(']').to_string(),
            None => bare.rsplit('/').next().unwrap_or(&bare).to_string(),
        };
        let shown = shown.replace('[', "\\[").replace(']', "\\]");
        let to = encode(&relative(self.path.parent()?, &goal)?);
        let heading = l.heading.as_ref().map(|h| format!("#{}", encode(h)));
        let heading = heading.unwrap_or_default();
        Some((l.start..l.end, format!("[{shown}]({to}{heading})")))
    }

    /// `[text](folder/Name.md)`: the new path.
    fn path_link(&self, l: &WikiLink, raw: &str) -> Option<String> {
        let Known { old, new } = self.known;
        let dir = self.path.parent()?;
        let at = wiki::join(self.was.parent()?, &l.target);
        let direct = self.links.was_there(self.known, &at);
        let was = match direct {
            true => at,
            false => old.resolve_path(&l.target, Some(&self.was))?.path.clone(),
        };
        let goal = self.links.forward(&was);
        let goes = |target: &str| {
            let there = new
                .resolve_path(target, Some(self.path))
                .is_some_and(|t| t.path == goal);
            wiki::join(dir, target) == goal || (!direct && there)
        };
        if goes(&l.target) {
            return None;
        }
        let written = l.target.replace('\\', "/");
        let mut to = None;
        // from the workspace's folder, or its name alone without extension
        if !direct || written.starts_with('/') {
            let rel = self.links.rel(&goal);
            let slash = if written.starts_with('/') { "/" } else { "" };
            if !slash.is_empty() || wiki::normalize(&written) == self.links.rel(&was).to_lowercase()
            {
                to = Some(format!("{slash}{rel}")).filter(|t| goes(t));
            }
        }
        let mut to = match to {
            Some(to) => to,
            None => relative(dir, &goal)?,
        };
        let note = wiki::ext_of(&to).filter(|e| wiki::NOTE_EXTS.contains(&e.as_str()));
        if let Some(e) = note.filter(|_| wiki::ext_of(&written).is_none()) {
            let bare = &to[..to.len() - e.len() - 1];
            if goes(bare) {
                to = bare.to_string();
            }
        }
        if written.starts_with("./") && !to.starts_with("../") {
            to.insert_str(0, "./");
        }
        if written.ends_with('/') && !to.ends_with('/') {
            to.push('/');
        }
        let angle = l.name.start > 0 && raw.chars().nth(l.name.start - 1) == Some('<');
        Some(if angle {
            to.replace('%', "%25")
                .replace('#', "%23")
                .replace('<', "%3C")
                .replace('>', "%3E")
        } else {
            encode(&to)
        })
    }

    /// The notes on a canvas (JSON), and the links in its cards of text.
    fn canvas(&self, text: &str) -> Vec<Edit> {
        static FIELD: OnceLock<fancy_regex::Regex> = OnceLock::new();
        let field = FIELD.get_or_init(|| {
            fancy_regex::Regex::new(r#""(file|text)"\s*:\s*("(?:[^"\\]|\\.)*")"#)
                .expect("a valid expression")
        });
        let mut out = Vec::new();
        for c in field.captures_iter(text).flatten() {
            let (Some(key), Some(value)) = (c.get(1), c.get(2)) else {
                continue;
            };
            let Ok(was) = serde_json::from_str::<String>(value.as_str()) else {
                continue;
            };
            let new = if key.as_str() == "file" {
                self.canvas_file(&was)
            } else {
                let edits = self.note(&was);
                (!edits.is_empty()).then(|| crate::replace_files::make(&was, &edits).0)
            };
            if let Some(json) = new.and_then(|n| serde_json::to_string(&n).ok()) {
                out.push((value.range(), json));
            }
        }
        out
    }

    /// The file of a note on a canvas: a path from the first folder that has
    /// it, or from the canvas's own.
    fn canvas_file(&self, file: &str) -> Option<String> {
        let roots = &self.links.real_roots;
        let was = roots
            .iter()
            .map(PathBuf::as_path)
            .chain(self.was.parent())
            .map(|r| wiki::join(r, file))
            .find(|p| self.links.was_there(self.known, p))?;
        let goal = self.links.forward(&was);
        let now: Vec<&Path> = roots
            .iter()
            .map(PathBuf::as_path)
            .chain(self.path.parent())
            .collect();
        let goes = |file: &str| {
            now.iter()
                .map(|r| wiki::join(r, file))
                .find(|p| nex_core::fs::exists(p) || self.known.new.has(p))
                == Some(goal.clone())
        };
        if goes(file) {
            return None;
        }
        now.iter()
            .filter_map(|r| goal.strip_prefix(r).ok())
            .map(|rest| rest.to_string_lossy().replace('\\', "/"))
            .find(|f| goes(f))
    }
}

/// `[name]: folder/Name.md`, which `[text][name]` links to. A footnote,
/// `[^1]: text`, is none.
fn definition(raw: &str) -> Option<WikiLink> {
    let t = raw.trim_start();
    let indent = raw.len() - t.len();
    let (name, rest) = t.strip_prefix('[')?.split_once("]:")?;
    if indent > 3 || name.is_empty() || name.starts_with('^') || name.contains(['[', ']']) {
        return None;
    }
    let blank = rest.len() - rest.trim_start().len();
    let after = match rest[blank..].strip_prefix('<') {
        Some(r) => r.split_once('>')?.1,
        None => (rest[blank..].split_once([' ', '\t'])).map_or("", |(_, r)| r),
    };
    // only a title can follow: else it is a sentence
    if !after.trim().is_empty() && !after.trim_start().starts_with(['"', '\'', '(']) {
        return None;
    }
    // read as `[name](folder/Name.md "title")`
    let head = format!("{}[{name}](", &raw[..indent]);
    let link = wiki::links_of(&format!("{head}{})", rest.trim_start()));
    let (mut l, _) = link.into_iter().find(|(_, path)| *path)?;
    // `]:` and the blanks stand for `](`
    let by = |n: usize| n + rest[..blank].chars().count();
    l.name = by(l.name.start)..by(l.name.end);
    Some(l)
}

/// `path` from the folder `dir`; none between two drives.
fn relative(dir: &Path, path: &Path) -> Option<String> {
    let (a, b): (Vec<Component>, Vec<Component>) =
        (dir.components().collect(), path.components().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if same == 0 {
        return None;
    }
    let mut out: Vec<String> = vec!["..".into(); a.len() - same];
    out.extend(
        b[same..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(if out.is_empty() {
        ".".into()
    } else {
        out.join("/")
    })
}

/// A path as it is written in `[text](path)`.
fn encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_ascii() && (c <= ' ' || "%#?()<>\"\\|`".contains(c)) {
            out += &format!("%{:02X}", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `files` are those there after the moves.
    fn links(moves: &[(&str, &str)], files: &[&str]) -> Links {
        let w = |p: &str| PathBuf::from(format!("/nex-no-such/{p}"));
        let links = Links {
            moves: moves.iter().map(|(a, b)| (w(a), w(b))).collect(),
            roots: vec![w("")],
            real_roots: vec![w("")],
            known: OnceLock::new(),
        };
        links.know(files.iter().map(|f| w(f)).collect(), &[]);
        links
    }

    fn fixed(l: &Links, path: &str, text: &str) -> String {
        let path = PathBuf::from(format!("/nex-no-such/{path}"));
        crate::replace_files::make(text, &l.edits(&path, text)).0
    }

    #[test]
    fn a_renamed_note() {
        let l = links(
            &[("notes/Old.md", "notes/New name.md")],
            &["notes/New name.md", "Home.md", "notes/b.md"],
        );
        for (was, now) in [
            ("é [[Old]] x", "é [[New name]] x"),
            ("[[ old#Top|shown]]", "[[ New name#Top|shown]]"),
            ("| ![[Old.md\\|a]] |", "| ![[New name.md\\|a]] |"),
            ("[[notes/Old]]", "[[notes/New name]]"),
            (
                "[a](notes/Old.md#T \"t\")",
                "[a](notes/New%20name.md#T \"t\")",
            ),
            ("[a](<./notes/Old.md>)", "[a](<./notes/New name.md>)"),
            ("[a](/notes/Old.md)", "[a](/notes/New%20name.md)"),
            // found by its name alone: a path that works everywhere
            ("[a](Old)", "[a](notes/New%20name)"),
            ("[a]:  notes/Old.md 't'", "[a]:  notes/New%20name.md 't'"),
            (
                "[[Old]] and [[b]] [[Old]]\r\n[[Old]]",
                "[[New name]] and [[b]] [[New name]]\r\n[[New name]]",
            ),
            // none of these is a link to it
            ("[Note]: Old is gone", "[Note]: Old is gone"),
            (
                "`[[Old]]` Old [[Older]] [^1]: notes/Old.md",
                "`[[Old]]` Old [[Older]] [^1]: notes/Old.md",
            ),
            ("```\n[[Old]]\n```\n", "```\n[[Old]]\n```\n"),
            (
                "[u](https://x.y/notes/Old.md)",
                "[u](https://x.y/notes/Old.md)",
            ),
        ] {
            assert_eq!(fixed(&l, "Home.md", was), now);
        }
        assert_eq!(
            fixed(&l, "notes/b.md", "[x](Old.md) [y](../notes/Old.md)"),
            "[x](New%20name.md) [y](New%20name.md)"
        );
        // its links to itself
        assert_eq!(
            fixed(&l, "notes/New name.md", "[[Old#a]] [x](Old.md#a)"),
            "[[New name#a]] [x](New%20name.md#a)"
        );
    }

    #[test]
    fn a_moved_note() {
        let l = links(
            &[("a/Note.md", "b/c/Note.md")],
            &[
                "b/c/Note.md",
                "a/pic.png",
                "a/Near.md",
                "z/Near.md",
                "Home.md",
            ],
        );
        // a name still finds it, a path does not
        assert_eq!(
            fixed(&l, "Home.md", "[[Note]] [[a/Note]] [n](a/Note.md)"),
            "[[Note]] [[b/c/Note]] [n](b/c/Note.md)"
        );
        // the note's own links: relative ones, and a name another note has too
        assert_eq!(
            fixed(
                &l,
                "b/c/Note.md",
                "![](pic.png) [h](../Home.md) [[Near]] ![[pic.png]] [m](Gone.md)"
            ),
            "![](../../a/pic.png) [h](../../Home.md) [[Near]] ![[pic.png]] [m](Gone.md)"
        );
        let l = links(
            &[("z/Note.md", "b/Note.md")],
            &["b/Note.md", "a/Near.md", "z/Near.md"],
        );
        assert_eq!(fixed(&l, "b/Note.md", "[[Near]]"), "[[z/Near]]");
    }

    #[test]
    fn a_moved_folder_and_several_moves() {
        let l = links(
            &[("a", "b/a2")],
            &["b/a2/One.md", "b/a2/in/Two.md", "Home.md"],
        );
        assert_eq!(
            fixed(&l, "Home.md", "[[a/One]] [[Two]] [t](a/in/Two.md)"),
            "[[b/a2/One]] [[Two]] [t](b/a2/in/Two.md)"
        );
        assert_eq!(
            fixed(&l, "b/a2/One.md", "[t](in/Two.md) [h](../Home.md)"),
            "[t](in/Two.md) [h](../../Home.md)"
        );
        // two notes that swapped their names
        let l = links(
            &[("A.md", "t.md"), ("B.md", "A.md"), ("t.md", "B.md")],
            &["A.md", "B.md", "Home.md"],
        );
        assert_eq!(fixed(&l, "Home.md", "[[A]] [b](B.md)"), "[[B]] [b](A.md)");
        // and back where it was
        let l = links(&[("A.md", "t.md"), ("t.md", "A.md")], &["A.md", "Home.md"]);
        assert_eq!(fixed(&l, "Home.md", "[[A]] [a](A.md)"), "[[A]] [a](A.md)");
    }

    #[test]
    fn names_that_are_taken_or_do_not_fit() {
        // the new name is that of another note too
        let l = links(
            &[("a/Old.md", "a/Plan.md")],
            &["a/Plan.md", "Plan.md", "Home.md"],
        );
        assert_eq!(
            fixed(&l, "Home.md", "[[Old]] [[Plan]]"),
            "[[a/Plan]] [[Plan]]"
        );
        // a link that meant the other one keeps meaning it
        let l = links(
            &[("Old.md", "a/Plan.md")],
            &["a/Plan.md", "b/Plan.md", "a/x.md"],
        );
        assert_eq!(fixed(&l, "a/x.md", "[[Plan]]"), "[[b/Plan]]");
        let l = links(&[("Old.md", "C# (1).md")], &["C# (1).md", "Home.md"]);
        assert_eq!(
            fixed(&l, "Home.md", "[[Old]] [[Old#My part|see]] [o](Old.md)"),
            "[C# (1)](C%23%20%281%29.md) [see](C%23%20%281%29.md#My%20part) [o](C%23%20%281%29.md)"
        );
    }

    #[test]
    fn a_canvas() {
        let l = links(
            &[("n/Old.md", "n/New \"é\".md")],
            &["n/New \"é\".md", "Board.canvas"],
        );
        let was = r#"{"nodes":[{"type":"file","file":"n/Old.md"},{"type":"text","text":"a\n[[Old]] \"q\""}]}"#;
        let now = r#"{"nodes":[{"type":"file","file":"n/New \"é\".md"},{"type":"text","text":"a\n[[New \"é\"]] \"q\""}]}"#;
        assert_eq!(fixed(&l, "Board.canvas", was), now);
        assert_eq!(fixed(&l, "Board.canvas", now), now);
    }
}
