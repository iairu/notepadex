//! The files that a synced Markdown note embeds: its pictures, handwriting
//! and recordings. This finds them in the text and names them to the engine
//! (`nex-sync`, `engine/embedded.rs`), which keeps them the same on every
//! device.
//!
//! * Only files in the note's folder, or below it, are synced: whoever wrote
//!   the note chose the names, and must not get at other files. On the other
//!   device, too, that is where they are found.
//! * A note that has no file on this device has a folder of its own for them
//!   in the configuration folder ([`base`]). When the note is saved
//!   somewhere, they are copied there with it ([`frame`]).
//! * What stays behind, because it is larger than 50 MB or elsewhere, is named
//!   in a bar at the bottom of the window ([`bar`]).

use super::*;
use egui::Stroke;
use nex_sync::{bad_name, LeftOut, MAX_EMBEDDED_BYTES};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// This many bytes of notes are looked through in one frame.
const AT_ONCE: usize = 1 << 20;

/// A file that a note embeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Embed {
    /// As the note writes it.
    src: String,
    file: Result<String, Why>,
}

/// Why a file is not synced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    TooLarge(u64),
    /// It is not in the folder of the note.
    Elsewhere,
    /// The note names it by its full path, which other devices don't have.
    FullPath,
    Hidden,
    /// Not every system can have a file of this name.
    Name,
}

#[derive(Default)]
struct Note {
    /// The document whose folder has the files, if the note has no file.
    doc: Option<DocId>,
    /// The folder of the note's file, as of the last frame.
    folder: Option<Option<PathBuf>>,
    /// The text that was looked through, whether as Markdown, and what it
    /// embeds.
    of: Option<(Key, bool)>,
    embeds: Vec<Embed>,
    looking: Option<(Key, Making<Vec<Embed>>)>,
    /// What the engine was told, unless it has to be told again.
    told: Option<(Option<String>, Vec<String>)>,
    /// What the user does not want to be told again.
    hidden: BTreeSet<String>,
    /// Which one "Show" goes to.
    next: usize,
}

#[derive(Default)]
pub(super) struct Embedded {
    /// By tab id.
    notes: HashMap<u64, Note>,
    left_out: Vec<LeftOut>,
    /// Files on their way to the folder a note was saved in.
    copying: Vec<(u64, Making<Vec<String>>)>,
}

/// The folder of a file. (In the browser a document's name is its path.)
fn folder_of(doc: &Document) -> Option<PathBuf> {
    let folder = doc.path.as_deref()?.parent()?;
    (!folder.as_os_str().is_empty()).then(|| folder.to_path_buf())
}

/// What stands before the relative paths of a note, for
/// [`crate::md_images::resolve`].
pub fn base(app: &App, index: usize) -> String {
    let tab = &app.tabs[index];
    let kept = match folder_of(&tab.doc) {
        Some(_) => None,
        None => app.cloud.embedded.folder(tab.id),
    };
    let path = kept.map(|folder| folder.join("note.md"));
    crate::md_images::base_uri(path.as_deref().or(tab.doc.path.as_deref()))
}

// ---- finding them ---------------------------------------------------------

/// What a Markdown text embeds, each once, as it is written.
fn sources(text: &str) -> Vec<String> {
    use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
    if !text.contains("![") && !text.contains('<') {
        return Vec::new();
    }
    let options = Options::ENABLE_WIKILINKS
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut out = Vec::new();
    for event in Parser::new_ext(text, options) {
        match event {
            // `![[Another note]]` is no file by this name
            Event::Start(Tag::Image {
                dest_url,
                link_type: LinkType::WikiLink { .. },
                ..
            }) => {
                let name = dest_url.split('#').next().unwrap_or_default();
                if Path::new(name).extension().is_some() {
                    out.push(name.to_owned());
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => out.push(dest_url.into_string()),
            Event::Html(html) | Event::InlineHtml(html) => {
                let mut html = html.into_string();
                for tag in ["video", "audio", "source"] {
                    for tag in [tag.to_owned(), tag.to_uppercase()] {
                        html = html.replace(&format!("<{tag}"), "<img");
                    }
                }
                out.extend(
                    crate::md_images::html_images(&html)
                        .into_iter()
                        .map(|i| i.0),
                );
            }
            _ => {}
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|s| !s.trim().is_empty() && seen.insert(s.clone()));
    out
}

/// The path of an embedded file from the note's folder; `None`: it is no
/// file, but on the web or in the text itself.
fn file_of(src: &str) -> Option<Result<String, Why>> {
    if src.starts_with("file:") {
        return Some(Err(Why::FullPath));
    }
    if src.contains("://") || src.starts_with("data:") {
        return None;
    }
    let name = src.split(['?', '#']).next().unwrap_or(src);
    let mut name = crate::md_images::percent_decode(name);
    if cfg!(windows) {
        name = name.replace('\\', "/");
    }
    if name.is_empty() {
        return None;
    }
    if crate::md_images::is_absolute(&name) {
        return Some(Err(Why::FullPath));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Some(Err(Why::Elsewhere));
                }
            }
            part => parts.push(part),
        }
    }
    let path = parts.join("/");
    if bad_name(&path).is_some() {
        return Some(Err(Why::Name));
    }
    // A note in the home folder could ask for its keys. What shows in a note
    // is fine: some programs keep it in a folder like ".attachments".
    let shows = crate::live_images::is_media(&path);
    if parts.iter().any(|p| p.starts_with('.')) && !shows {
        return Some(Err(Why::Hidden));
    }
    Some(Ok(path))
}

fn find(text: &str) -> Vec<Embed> {
    let all = sources(text).into_iter();
    all.filter_map(|src| {
        let file = file_of(&src)?;
        Some(Embed { src, file })
    })
    .collect()
}

impl Embedded {
    /// Where the files of a note without a file are.
    fn folder(&self, tab: u64) -> Option<PathBuf> {
        Host::embedded_folder(self.notes.get(&tab)?.doc.as_deref()?)
    }

    /// The tab is this document of the cloud.
    pub fn is_doc(&mut self, tab: u64, doc: &str) {
        let note = self.notes.entry(tab).or_default();
        let before = note.doc.replace(doc.to_owned());
        if before.as_deref() == Some(doc) {
            return;
        }
        note.told = None;
        // It was closed on another device, but kept here, and is a new
        // document of the cloud now.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(from) = before.and_then(|d| Host::embedded_folder(&d)) {
            if let Some(to) = Host::embedded_folder(doc).filter(|_| from.is_dir()) {
                let _ = std::fs::rename(from, to);
            }
        }
    }

    /// The text of the tab came from the cloud: the engine waits to hear what
    /// it embeds.
    pub fn arrived(&mut self, tab: u64) {
        if let Some(note) = self.notes.get_mut(&tab) {
            note.told = None;
        }
    }

    pub fn unlinked(&mut self) {
        self.left_out.clear();
        for note in self.notes.values_mut() {
            note.told = None;
        }
    }

    pub fn left_out(&mut self, list: Vec<LeftOut>) {
        self.left_out = list;
    }
}

/// Tells the engine what the notes embed. True when there is something new.
pub(super) fn report(app: &App, cloud: &mut Cloud, ctx: &egui::Context) -> bool {
    let mut news = false;
    let mut looked = 0;
    for (index, tab) in app.tabs.iter().enumerate() {
        let state = key(&tab.doc);
        let Some(tracked) = cloud.tracked.get(&tab.id) else {
            continue;
        };
        // Only once the engine has this text: what a text that nobody else
        // has no longer embeds must not go before it.
        if tracked.sent != state {
            continue;
        }
        let doc = tracked.doc.clone();
        let Some(note) = cloud.embedded.notes.get_mut(&tab.id) else {
            continue;
        };
        // (Its language can change without its text.)
        let state = (state, crate::markdown::is_markdown(app, index));
        if note.of != Some(state) {
            let made = match &note.looking {
                _ if !state.1 => Vec::new(),
                Some((of, making)) if *of == state.0 => match making.take() {
                    Some(made) => made.unwrap_or_default(),
                    None => continue,
                },
                _ if cfg!(target_arch = "wasm32") || tab.doc.len_bytes() <= SMALL => {
                    if looked > AT_ONCE {
                        ctx.request_repaint();
                        continue;
                    }
                    looked += tab.doc.len_bytes();
                    find(&tab.doc.text())
                }
                _ => {
                    let text = tab.doc.frozen_text();
                    let making = Making::start(ctx, move || find(&text.into_text()));
                    note.looking = Some((state.0, making));
                    continue;
                }
            };
            note.looking = None;
            note.embeds = made;
            note.of = Some(state);
        }
        let folder = folder_of(&tab.doc).and_then(|f| f.to_str().map(str::to_owned));
        let same = |told: &(Option<String>, Vec<String>)| {
            told.0 == folder && told.1.iter().eq(files(&note.embeds))
        };
        if note.told.as_ref().is_some_and(same) {
            continue;
        }
        let files: Vec<String> = files(&note.embeds).cloned().collect();
        let first = note.told.is_none();
        note.told = Some((folder.clone(), files.clone()));
        news |= !first || !files.is_empty();
        cloud.send(Command::SetEmbedded {
            id: doc,
            folder,
            files,
        });
    }
    news
}

fn files(embeds: &[Embed]) -> impl Iterator<Item = &String> {
    embeds.iter().filter_map(|e| e.file.as_ref().ok())
}

// ---- when they arrive -----------------------------------------------------

/// [`Action::Embedded`]: the file at `path` from the folder of `doc` is new.
pub(super) fn shows(app: &mut App, cloud: &Cloud, ctx: &egui::Context, doc: &str, path: &str) {
    let Some(tab) = cloud.tab_of(doc) else { return };
    let Some(index) = app.tabs.iter().position(|t| t.id == tab) else {
        return;
    };
    let folder = folder_of(&app.tabs[index].doc).or_else(|| cloud.embedded.folder(tab));
    let Some(folder) = folder else { return };
    if let Some(note) = cloud.embedded.notes.get(&tab) {
        anew(ctx, &folder, note, path);
    }
    crate::ink::arrived(app, &folder.join(path));
}

/// Has the pictures of the file at `path` read again.
fn anew(ctx: &egui::Context, folder: &Path, note: &Note, path: &str) {
    let base = crate::md_images::base_uri(Some(&folder.join("note.md")));
    let of_it = |e: &&Embed| e.file.as_ref().is_ok_and(|f| f == path);
    for embed in note.embeds.iter().filter(of_it) {
        ctx.forget_image(&crate::md_images::resolve(&embed.src, &base));
    }
    #[cfg(not(target_arch = "wasm32"))]
    crate::note_audio::film::forget(&folder.join(path));
    ctx.request_repaint();
}

/// Copies the files that a text embeds from the folder of its document to
/// `folder`, where there are none of these names. Returns the paths.
#[cfg(not(target_arch = "wasm32"))]
fn copy_to(folder: &str, doc: &str, embeds: &[Embed]) -> Vec<String> {
    use nex_sync::{EmbeddedHost, Place};
    let Some(disk) = Host::folders() else {
        return Vec::new();
    };
    let copy = |path: &&String| {
        let read = disk.read(Place::Kept(doc), path);
        read.is_ok_and(|(_, bytes)| {
            let to = Place::Beside(folder);
            EmbeddedHost::write(&disk, to, path, &bytes, None).is_ok()
        })
    };
    files(embeds).filter(copy).cloned().collect()
}

/// A note that got a file takes its pictures along.
fn follow(app: &mut App, ctx: &egui::Context) {
    let embedded = &mut app.cloud.embedded;
    let open: BTreeSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    embedded.notes.retain(|id, _| open.contains(id));
    #[cfg(not(target_arch = "wasm32"))]
    for tab in &app.tabs {
        let Some(note) = embedded.notes.get_mut(&tab.id) else {
            continue;
        };
        let now = folder_of(&tab.doc);
        if note.folder.as_ref() == Some(&now) {
            continue;
        }
        let before = note.folder.replace(now.clone());
        let to = now.and_then(|f| f.to_str().map(str::to_owned));
        if let (Some(None), Some(to), Some(doc)) = (before, to, note.doc.clone()) {
            if Host::embedded_folder(&doc).is_some_and(|f| f.is_dir()) {
                let text = tab.doc.frozen_text();
                let copy = move || copy_to(&to, &doc, &find(&text.into_text()));
                let copying = Making::start(ctx, copy);
                embedded.copying.push((tab.id, copying));
            }
        }
    }
    let notes = &embedded.notes;
    embedded.copying.retain(|(tab, copying)| {
        let Some(copied) = copying.take() else {
            return true;
        };
        let note = notes.get(tab);
        if let Some((note, Some(Some(folder)))) = note.map(|n| (n, &n.folder)) {
            for path in copied.unwrap_or_default() {
                anew(ctx, folder, note, &path);
            }
        }
        false
    });
}

// ---- the bar --------------------------------------------------------------

fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / MB as f64;
    match mb {
        mb if mb >= 1024.0 => format!("{:.1} GB", mb / 1024.0),
        // (never "50 MB, more than 50 MB")
        mb if mb < 100.0 => format!("{:.1} MB", (mb * 10.0).ceil() / 10.0),
        mb => format!("{mb:.0} MB"),
    }
}

/// The last part of a path, not too long.
fn short_name(src: &str) -> String {
    const MOST: usize = 40;
    let name = src.split(['?', '#']).next().unwrap_or(src);
    let name = crate::md_images::percent_decode(name);
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.char_indices().nth(MOST) {
        Some((at, _)) => format!("{}…", &name[..at]),
        None => name.to_owned(),
    }
}

/// "talk.mp4 (62.0 MB), plan.png and 3 more".
fn summary(left: &[(String, Why)]) -> String {
    const NAMED: usize = 2;
    let name = |(src, why): &(String, Why)| match why {
        Why::TooLarge(size) => format!("{} ({})", short_name(src), size_text(*size)),
        _ => short_name(src),
    };
    let mut parts: Vec<String> = left.iter().take(NAMED).map(name).collect();
    if left.len() > NAMED {
        parts.push(crate::said!("{} more", left.len() - NAMED));
    }
    let last = parts.pop().unwrap_or_default();
    match parts.is_empty() {
        true => last,
        false => crate::said!("{} and {last}", parts.join(", ")),
    }
}

/// All of them, with the reasons, for the tooltip.
fn reasons(left: &[(String, Why)]) -> String {
    const NAMED: usize = 12;
    let mut lines = vec![
        "These files stay on this device: on your other devices the note is without them."
            .to_owned(),
    ];
    lines.extend(left.iter().take(NAMED).map(|(src, why)| {
        let why = match why {
            Why::TooLarge(size) => format!(
                "{}, and the limit is {} MB for each file",
                size_text(*size),
                MAX_EMBEDDED_BYTES / MB as u64
            ),
            Why::Elsewhere => "not in the folder of the note".into(),
            Why::FullPath => "named by its full path, not from the folder of the note".into(),
            Why::Hidden => crate::native_lang::ui("a hidden file").into_owned(),
            Why::Name => "not every system can have a file of this name".into(),
        };
        format!("• {}: {why}", short_name(src))
    }));
    if left.len() > NAMED {
        lines.push(format!("• {} more", left.len() - NAMED));
    }
    lines.join("\n")
}

/// What of the note in `tab` is not synced.
fn left_of(cloud: &Cloud, tab: u64) -> Vec<(String, Why)> {
    let synced = cloud.status.linked && cloud.settings.choices.documents;
    let Some(tracked) = cloud.tracked.get(&tab).filter(|_| synced) else {
        return Vec::new();
    };
    let Some(note) = cloud.embedded.notes.get(&tab) else {
        return Vec::new();
    };
    let sizes = &cloud.embedded.left_out;
    let too_large = |path: &str| {
        let it = sizes
            .iter()
            .find(|l| l.doc == tracked.doc && l.path == path);
        it.map(|l| Why::TooLarge(l.size))
    };
    let embeds = note.embeds.iter();
    let left = embeds.filter_map(|e| {
        let why = match &e.file {
            Ok(path) => too_large(path)?,
            Err(why) => *why,
        };
        Some((e.src.clone(), why))
    });
    left.filter(|(src, _)| !note.hidden.contains(src)).collect()
}

enum Answer {
    Show,
    NotNow,
}

/// Once a frame, after the documents were drawn: the bar that names what of
/// the note is not synced. `above`: the height of other bars in this place.
pub fn frame(app: &mut App, ctx: &egui::Context, above: f32) {
    follow(app, ctx);
    if app.tabs.is_empty() || app.modes.bare() {
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let doc_index = crate::views::document_index(app, index);
    let id = app.tabs[doc_index].id;
    let left = left_of(&app.cloud, id);
    if left.is_empty() {
        return;
    }
    let Some(answer) = bar(ctx, &app.theme, &left, above) else {
        return;
    };
    let Some(note) = app.cloud.embedded.notes.get_mut(&id) else {
        return;
    };
    match answer {
        Answer::NotNow => note.hidden.extend(left.into_iter().map(|(src, _)| src)),
        Answer::Show => {
            let (src, _) = &left[note.next % left.len()];
            note.next += 1;
            let doc = &mut app.tabs[doc_index].doc;
            let line = (0..doc.len_lines()).find_map(|l| {
                let text = doc.line_text(l);
                let at = text.find(src.as_str())?;
                Some(doc.line_start(l) + text[..at].chars().count())
            });
            if let Some(at) = line {
                doc.select(at, at + src.chars().count());
                app.tabs[index].view.reveal_caret = true;
            }
        }
    }
    let editor = egui::Id::unique(("editor", app.tabs[index].id));
    ctx.memory_mut(|m| m.request_focus(editor));
    ctx.request_repaint();
}

fn bar(
    ctx: &egui::Context,
    t: &crate::theme::Theme,
    left: &[(String, Why)],
    above: f32,
) -> Option<Answer> {
    let mut answer = None;
    egui::Area::new(egui::Id::unique("not_synced_bar"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-24.0, -40.0 - above))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(t.dialog_bg)
                .stroke(Stroke::new(1.5, t.link))
                .show(ui, |ui| {
                    ui.visuals_mut().override_text_color = Some(t.text);
                    ui.horizontal(|ui| {
                        ui.label(format!("Not synced to the cloud: {}", summary(left)))
                            .on_hover_text(reasons(left));
                        let show = if left.len() > 1 { "Show Next" } else { "Show" };
                        if ui.button(show).clicked() {
                            answer = Some(Answer::Show);
                        }
                        if ui.button("Not Now").clicked() {
                            answer = Some(Answer::NotNow);
                        }
                    });
                });
        });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_note_embeds() {
        let text = "---\ntitle: x\n---\n# A\n![a](img/a%20b.png \"t\") ![w](https://e.com/x.png)\n\
                    ![[talk.mp3#t=5]] ![[Other note]] ![r][ref] [a link](secret.pdf)\n\n\
                    ```\n![code](code.png)\n```\n\n\
                    <video controls>\n<source src=\"film.mp4\">\n</video>\n\n\
                    ![d](data:image/png;base64,AAAA) ![a](img/a%20b.png)\n\n\
                    | t |\n|---|\n| ![](in-table.svg) |\n\n[ref]: <by ref.png>\n";
        let files: Vec<String> = find(text).into_iter().map(|e| e.file.unwrap()).collect();
        let want = [
            "img/a b.png",
            "talk.mp3",
            "by ref.png",
            "film.mp4",
            "in-table.svg",
        ];
        assert_eq!(files, want);
    }

    #[test]
    fn only_files_in_the_folder_of_the_note() {
        let ok = |p: &str| Some(Ok(p.to_owned()));
        assert_eq!(file_of("./img/../a.png?raw=1#x"), ok("a.png"));
        assert_eq!(file_of(".attachments/a.png"), ok(".attachments/a.png"));
        for (src, why) in [
            ("../a.png", Why::Elsewhere),
            ("img/../../a.png", Why::Elsewhere),
            ("%2e%2e/a.png", Why::Elsewhere),
            ("/etc/passwd", Why::FullPath),
            ("%2Fetc/passwd", Why::FullPath),
            ("C:\\Users\\me\\a.png", Why::FullPath),
            ("\\\\server\\share\\a.png", Why::FullPath),
            ("//server/share/a.png", Why::FullPath),
            ("file:///etc/passwd", Why::FullPath),
            (".ssh/id_rsa", Why::Hidden),
            (".env", Why::Hidden),
            ("nul.png", Why::Name),
            ("a:b.png", Why::Name),
        ] {
            assert_eq!(file_of(src), Some(Err(why)), "{src}");
        }
        for none in ["https://e.com/a.png", "data:image/png;base64,AA", "#x"] {
            assert_eq!(file_of(none), None, "{none}");
        }
    }

    #[test]
    fn in_words() {
        let large = |name: &str, size| (name.to_owned(), Why::TooLarge(size));
        let one = [large("v/my%20talk.mp4", MAX_EMBEDDED_BYTES + 1)];
        assert_eq!(summary(&one), "my talk.mp4 (50.1 MB)");
        assert!(reasons(&one).contains("the limit is 50 MB for each file"));
        let more = [
            large("a.mp4", 3 << 30),
            ("../b.png".to_owned(), Why::Elsewhere),
            large("c.mp4", 200 << 20),
            large("d.mp4", 200 << 20),
        ];
        assert_eq!(summary(&more), "a.mp4 (3.0 GB), b.png and 2 more");
    }
}
