//! View > Live Markdown Editing: pictures. A line with `![alt](src)` (or
//! an `<img src>`) shows its pictures on rows of their own under it, as
//! Obsidian's Live Preview and Typora do; the line keeps its row and its
//! source. The pictures are found as Markdown Preview finds them
//! (md_images): a path relative to the note, an absolute one, a `file://`
//! URL, a web address or a `data:` URL.
//!
//! A picture pasted into the note (Ctrl+V of a screenshot), or a picture
//! file dropped on it, is saved in the note's folder and linked where the
//! caret is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::load::{SizeHint, TexturePoll};
#[cfg(not(target_arch = "wasm32"))]
use egui::ColorImage;
use egui::{pos2, vec2, Color32, Context, FontId, Painter, Rect, TextureId};

/// The tallest a picture is drawn, in points (it keeps its proportions).
pub const MAX_HEIGHT: f32 = 480.0;
/// The room between pictures on a row, and above and below them.
const GAP: f32 = 6.0;

/// The extensions of the picture files a drop links in the note.
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"];

/// The extensions of the files that are heard rather than seen
/// (crate::note_audio): those nex-speech reads.
const SOUNDS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "mp4", "mov", "wav", "flac", "ogg", "oga", "opus", "webm", "mkv",
    "mka", "aif", "aiff", "caf", "mp2",
];

/// Those of [`SOUNDS`] that can have pictures.
const FILMS: &[&str] = &["mp4", "mov", "webm", "mkv"];

/// The player of a recording, in points.
const PLAYER: egui::Vec2 = vec2(560.0, 36.0);
/// The widest a video is drawn.
const FILM_WIDTH: f32 = 800.0;
/// The player below a video needs this much.
const FILM_LEAST: f32 = 320.0;

/// The size of the player of `src` in `width`, with the picture above it if
/// `src` is a video of the size `film`. `wanted`: the width that the document
/// gives it.
pub fn player_size(film: Option<egui::Vec2>, width: f32, wanted: Option<f32>) -> egui::Vec2 {
    let width = width.max(32.0);
    let Some(film) = film else {
        return vec2(PLAYER.x.min(width), PLAYER.y);
    };
    let most = match wanted {
        Some(w) if w >= 1.0 => w.min(width),
        _ => FILM_WIDTH.min(width),
    };
    let film = match wanted {
        // (also larger than it is, as browsers do)
        Some(_) => film * (most / film.x.max(1.0)).min(2.0 * MAX_HEIGHT / film.y.max(1.0)),
        None => fit(film, most),
    };
    vec2(film.x.max(FILM_LEAST).min(width), film.y + PLAYER.y)
}

/// Whether the link `src` is a recording.
pub fn is_sound(src: &str) -> bool {
    is_one_of(src, SOUNDS)
}

/// Whether the link `src` may be a video. It is a recording too
/// ([`is_sound`]), and the file may have only sound.
pub fn is_film(src: &str) -> bool {
    is_one_of(src, FILMS)
}

/// Whether `path` is something that shows in a note: a picture, a recording
/// or a PDF.
pub fn is_media(path: &str) -> bool {
    is_sound(path) || is_one_of(path, PICTURES) || is_one_of(path, &["pdf"])
}

fn is_one_of(src: &str, kinds: &[&str]) -> bool {
    let name = src.split(['?', '#']).next().unwrap_or(src);
    !name.starts_with("data:")
        && name
            .rsplit_once('.')
            .is_some_and(|(_, e)| kinds.contains(&e.to_ascii_lowercase().as_str()))
}

/// The pictures line `text` names: each `![alt](src)` and `<img src>`.
pub fn images_of(text: &str) -> Vec<String> {
    if !text.contains("![") {
        let lower = text.to_ascii_lowercase();
        if let Some(m) = crate::md_images::html_media(text).filter(|m| is_sound(&m.src)) {
            return vec![m.src];
        }
        if !lower.contains("<img") {
            return Vec::new();
        }
    }
    use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
    let mut out = Vec::new();
    for event in Parser::new_ext(text, Options::ENABLE_WIKILINKS) {
        match event {
            // Obsidian's `![[picture.png]]`; another note is no picture
            Event::Start(Tag::Image {
                dest_url,
                link_type: LinkType::WikiLink { .. },
                ..
            }) => {
                let name = dest_url.rsplit('.').next().unwrap_or_default();
                if PICTURES.contains(&name.to_ascii_lowercase().as_str()) || is_sound(&dest_url) {
                    out.push(dest_url.to_string());
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) if !dest_url.is_empty() => {
                out.push(dest_url.to_string())
            }
            Event::Html(h) | Event::InlineHtml(h) => {
                out.extend(crate::md_images::html_images(&h).into_iter().map(|i| i.0))
            }
            _ => {}
        }
    }
    out
}

/// Whether line `text` is a picture and nothing else: the picture then
/// stands in its place.
pub fn only_picture(text: &str) -> bool {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let t = text.trim();
    t.starts_with("![")
        && Parser::new_ext(t, Options::ENABLE_WIKILINKS)
            .into_offset_iter()
            .any(|(e, r)| matches!(e, Event::Start(Tag::Image { .. })) && r == (0..t.len()))
}

/// How a picture under a line shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Picture(TextureId),
    /// Something else is drawn there: a player (crate::note_audio), or the
    /// drawing that is drawn on (crate::ink).
    Other,
    Loading,
    Failed(String),
}

/// A picture placed under its line: where, from the top left of the
/// line's picture rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub src: String,
    pub rect: Rect,
    pub shown: Shown,
}

/// A picture that was drawn last frame, on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub src: String,
    pub rect: Rect,
}

/// The pictures under one line, and the rows they take.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LinePics {
    pub rows: usize,
    /// They stand in place of the line's text.
    pub over: bool,
    pub placed: Vec<Placed>,
}

/// The size a picture is drawn at: scaled down to fit `width` and
/// [`MAX_HEIGHT`].
pub fn fit(size: egui::Vec2, width: f32) -> egui::Vec2 {
    fit_in(size, width, MAX_HEIGHT)
}

fn fit_in(size: egui::Vec2, width: f32, height: f32) -> egui::Vec2 {
    let scale = (width.max(32.0) / size.x.max(1.0))
        .min(height / size.y.max(1.0))
        .min(1.0);
    size * scale
}

/// Lays out pictures of the sizes given (already made to fit; None: not
/// loaded, or failed) left to right in `width`, a row after another. The
/// rows of `row_h` they take.
pub fn place(sizes: &[Option<egui::Vec2>], width: f32, row_h: f32) -> (Vec<Rect>, usize) {
    let width = width.max(32.0);
    let mut rects = Vec::with_capacity(sizes.len());
    let (mut x, mut y, mut tallest) = (0.0f32, GAP, 0.0f32);
    for size in sizes {
        let size = match size {
            Some(s) if s.x > 0.0 && s.y > 0.0 => *s,
            // a note in place of the picture: a row of the width
            _ => vec2(width, row_h),
        };
        if x > 0.0 && x + size.x > width {
            x = 0.0;
            y += tallest + GAP;
            tallest = 0.0;
        }
        rects.push(Rect::from_min_size(pos2(x, y), size));
        x += size.x + GAP;
        tallest = tallest.max(size.y);
    }
    if rects.is_empty() {
        return (rects, 0);
    }
    let bottom = y + tallest + GAP;
    (rects, (bottom / row_h.max(1.0)).ceil() as usize)
}

/// Once a frame, before the editor lays out its rows: the pictures of
/// every line that names some, loaded (or loading) and placed in `width`.
/// `raw` are the lines that show their source.
pub fn size(
    ctx: &Context,
    live: &mut crate::live_markdown::LiveView,
    raw: &[(usize, usize)],
    row_h: f32,
    width: f32,
) {
    crate::md_images::install(ctx);
    let hint = SizeHint::Scale(ctx.pixels_per_point().into());
    let mut pics = BTreeMap::new();
    for (line, only, srcs) in live.blocks.images() {
        let mut shown = Vec::with_capacity(srcs.len());
        let mut sizes = Vec::with_capacity(srcs.len());
        for src in srcs {
            // a recording, and a drawing that is drawn on: others draw those
            let sheet = live.sheet.as_ref().filter(|s| s.0 == *src);
            let other = match sheet {
                Some((_, size)) => Some(fit_in(*size, width, f32::INFINITY)),
                None => is_sound(src).then(|| player_size(film_size(ctx, src, live), width, None)),
            };
            if let Some(size) = other {
                shown.push(Shown::Other);
                sizes.push(Some(size));
                continue;
            }
            let uri = crate::md_images::resolve(src, &live.base);
            // handwriting is as tall as it is
            let height = match crate::md_images::is_drawing(ctx, &uri) {
                true => f32::INFINITY,
                false => MAX_HEIGHT,
            };
            let (s, size) = match ctx.try_load_texture(&uri, egui::TextureOptions::LINEAR, hint) {
                Ok(TexturePoll::Ready { texture }) => (
                    Shown::Picture(texture.id),
                    Some(fit_in(texture.size, width, height)),
                ),
                Ok(TexturePoll::Pending { .. }) => (Shown::Loading, None),
                Err(e) => (Shown::Failed(e.to_string()), None),
            };
            shown.push(s);
            sizes.push(size);
        }
        let (rects, rows) = place(&sizes, width, row_h);
        let placed: Vec<Placed> = srcs
            .iter()
            .zip(shown)
            .zip(rects)
            .map(|((src, shown), rect)| Placed {
                src: src.clone(),
                rect,
                shown,
            })
            .collect();
        let ready = placed
            .iter()
            .all(|p: &Placed| matches!(p.shown, Shown::Picture(_) | Shown::Other));
        let over = *only && ready && !crate::live_markdown::is_raw(raw, *line);
        pics.insert(*line, LinePics { rows, over, placed });
    }
    // (over its line, a picture has the line's own row too)
    live.image_rows = pics
        .iter()
        .map(|(&l, p)| (l, p.rows - p.over as usize))
        .collect();
    live.pics = Arc::new(pics);
}

/// The size of the video `src` of the note, once it is known.
fn film_size(
    ctx: &Context,
    src: &str,
    live: &crate::live_markdown::LiveView,
) -> Option<egui::Vec2> {
    if !is_film(src) {
        return None;
    }
    let uri = crate::md_images::resolve(src, &live.base);
    #[cfg(target_arch = "wasm32")]
    return crate::web_film::size(ctx, &uri);
    #[cfg(not(target_arch = "wasm32"))]
    crate::note_audio::film::size(ctx, &crate::md_images::local_path(&uri)?)
}

/// Draws the pictures of a line on its picture rows, from `at`.
pub fn paint(painter: &Painter, at: egui::Pos2, pics: &LinePics, font: &FontId, fg: Color32) {
    let faded = fg.gamma_multiply(0.55);
    for p in &pics.placed {
        let r = p.rect.translate(at.to_vec2());
        match &p.shown {
            Shown::Picture(id) => {
                painter.image(
                    *id,
                    r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            #[cfg(target_arch = "wasm32")]
            Shown::Other if is_sound(&p.src) && !is_film(&p.src) => {
                painter.text(
                    r.left_center(),
                    egui::Align2::LEFT_CENTER,
                    format!("🔊 {}: recordings play in the desktop app", p.src),
                    font.clone(),
                    faded,
                );
            }
            Shown::Other => {}
            Shown::Loading => {
                painter.text(
                    r.left_center(),
                    egui::Align2::LEFT_CENTER,
                    crate::said!("Loading {}…", p.src),
                    font.clone(),
                    faded,
                );
            }
            Shown::Failed(e) => {
                painter.text(
                    r.left_center(),
                    egui::Align2::LEFT_CENTER,
                    format!("⚠ {e}"),
                    font.clone(),
                    faded,
                );
            }
        }
    }
}

// ---- pasting and dropping pictures ----------------------------------------

/// `src` as a Markdown link destination: `/` between folders, and the
/// characters a destination can't hold written as `%xx`.
pub fn link_of(rel: &Path) -> String {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let mut out = String::new();
    for c in parts.join("/").chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
/// The Markdown that shows the picture at `rel` (from the note's folder).
pub fn markdown_for(rel: &Path) -> String {
    let alt = rel
        .file_stem()
        .map(|s| s.to_string_lossy().replace(['[', ']'], ""))
        .unwrap_or_default();
    format!("![{alt}]({})", link_of(rel))
}

/// A name in `dir` no file has: `stem.ext`, else `stem-2.ext` and on.
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while nex_core::fs::exists(&path) {
        path = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    path
}

#[cfg(not(target_arch = "wasm32"))]
/// `pasted-image-20261220-194830`: the local date and time.
pub fn pasted_stem(secs: i64) -> String {
    stamped("pasted-image", secs)
}

/// `what-20261220-194830`: a name with the local date and time.
pub fn stamped(what: &str, secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = crate::commands::civil_from_days(days);
    format!(
        "{what}-{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Saves a pasted picture as PNG in the folder of the note at `note`;
/// returns the file's path relative to that folder.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_pasted(note: &Path, image: &ColorImage, secs: i64) -> Result<PathBuf, String> {
    let dir = note.parent().ok_or("The note has no folder")?;
    crate::drives::check(dir)?;
    let [w, h] = image.resolution();
    let rgba: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|c| c.to_srgba_unmultiplied())
        .collect();
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
        .ok_or("The pasted picture is empty")?;
    let path = free_name(dir, &pasted_stem(secs), "png");
    buf.save_with_format(&path, image::ImageFormat::Png)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.strip_prefix(dir).unwrap_or(&path).to_path_buf())
}

/// Links a dropped picture file in the note at `note`: one in the note's
/// folder (or under it) as it is, any other copied there first. Returns
/// its path relative to the note's folder.
#[cfg(not(target_arch = "wasm32"))]
pub fn take_dropped(note: &Path, file: &Path) -> Result<PathBuf, String> {
    let dir = note.parent().ok_or("The note has no folder")?;
    if let Ok(rel) = file.strip_prefix(dir) {
        return Ok(rel.to_path_buf());
    }
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into());
    let ext = file
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "png".into());
    crate::drives::check(dir)?;
    crate::drives::check(file)?;
    let to = free_name(dir, &stem, &ext);
    std::fs::copy(file, &to).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(to.strip_prefix(dir).unwrap_or(&to).to_path_buf())
}

#[cfg(not(target_arch = "wasm32"))]
/// Whether `path` is a picture or a recording (by its extension).
pub fn is_picture(path: &Path) -> bool {
    if is_sound(&path.to_string_lossy()) {
        return true;
    }
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| PICTURES.contains(&e.as_str()))
}

/// The tab whose note takes a paste or a drop: the active editor's, when
/// it shows a Markdown note rendered live.
fn live_tab(app: &crate::app::App) -> Option<(usize, usize)> {
    if app.tabs.is_empty() {
        return None;
    }
    let index = app.active.min(app.tabs.len() - 1);
    app.tabs[index].view.live_md.as_ref()?;
    Some((index, crate::views::document_index(app, index)))
}

#[cfg(not(target_arch = "wasm32"))]
/// Puts the links `md` at the caret of the note of tab `doc_index`, a line
/// of their own when the caret is in the middle of text.
fn insert_links(app: &mut crate::app::App, doc_index: usize, md: &[String]) {
    if md.is_empty() {
        return;
    }
    let doc = &mut app.tabs[doc_index].doc;
    let start = doc.sel.start();
    let line = doc.line_of(start);
    let before = start > doc.line_start(line);
    let mut text = md.join("\n");
    if before {
        text.insert(0, '\n');
    }
    doc.insert(&text);
}

/// Once a frame: the pictures pasted into the active note are saved next
/// to it and linked.
pub fn frame(app: &mut crate::app::App, ctx: &Context) {
    let Some((index, doc_index)) = live_tab(app) else {
        return;
    };
    let pasted = match app.tabs[index].view.live_md.as_mut() {
        Some(l) if !l.pasted.is_empty() => std::mem::take(&mut l.pasted),
        _ => return,
    };
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (pasted, doc_index);
        app.notify(
            ctx,
            "The web app can't save pasted pictures: link them by a web address",
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(note) = app.tabs[doc_index].doc.path.clone() else {
            app.notify(
                ctx,
                "Save the note first: a pasted picture is saved next to it",
            );
            return;
        };
        let mut links = Vec::new();
        for (k, image) in pasted.iter().enumerate() {
            match save_pasted(&note, image, crate::platform::clock_secs() + k as i64) {
                Ok(rel) => links.push(markdown_for(&rel)),
                Err(e) => app.notify(ctx, format!("The picture could not be saved: {e}")),
            }
        }
        insert_links(app, doc_index, &links);
    }
}

/// Picture files dropped on the window while a note is shown live are
/// linked in it (copied next to it first); returns the files left to open.
#[cfg(not(target_arch = "wasm32"))]
pub fn drop_files(app: &mut crate::app::App, ctx: &Context, files: Vec<PathBuf>) -> Vec<PathBuf> {
    let Some((_, doc_index)) = live_tab(app) else {
        return files;
    };
    let (pictures, rest): (Vec<PathBuf>, Vec<PathBuf>) =
        files.into_iter().partition(|f| is_picture(f));
    if pictures.is_empty() {
        return rest;
    }
    let Some(note) = app.tabs[doc_index].doc.path.clone() else {
        app.notify(
            ctx,
            "Save the note first: a dropped picture is linked next to it",
        );
        return rest;
    };
    let mut links = Vec::new();
    for file in &pictures {
        match take_dropped(&note, file) {
            Ok(rel) => links.push(markdown_for(&rel)),
            Err(e) => app.notify(ctx, format!("The picture could not be copied: {e}")),
        }
    }
    insert_links(app, doc_index, &links);
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_pictures_in_a_line() {
        assert_eq!(
            images_of("a ![one](img/a.png) and ![two](https://e.com/b.svg \"t\")"),
            vec!["img/a.png", "https://e.com/b.svg"]
        );
        assert_eq!(
            images_of(r#"<img src="logo.png" width=40>"#),
            vec!["logo.png"]
        );
        assert!(images_of("[a link](x.png)").is_empty());
        assert!(images_of("plain text").is_empty());
    }

    #[test]
    fn a_picture_alone_on_its_line() {
        assert_eq!(images_of("![[my pic.png]] ![[Note]]"), vec!["my pic.png"]);
        assert!(only_picture(" ![a](b.png \"t\")"));
        assert!(only_picture("![[a.png]]"));
        assert!(!only_picture("![a](b.png) and text"));
        assert!(!only_picture("![a](b.png) ![a](c.png)"));
    }

    #[test]
    fn places_pictures_in_rows() {
        let sizes = [
            Some(vec2(100.0, 50.0)),
            Some(vec2(100.0, 80.0)),
            Some(fit(vec2(1000.0, 1000.0), 300.0)),
            None,
        ];
        let (rects, rows) = place(&sizes, 300.0, 16.0);
        // two side by side, the big one on a row of its own, scaled to the width
        assert_eq!(rects[0].min, pos2(0.0, GAP));
        assert_eq!(rects[1].min.x, 100.0 + GAP);
        assert_eq!(rects[2].min, pos2(0.0, GAP + 80.0 + GAP));
        assert_eq!(rects[2].size(), vec2(300.0, 300.0));
        // a picture not loaded yet: a row for its note
        assert_eq!(rects[3].height(), 16.0);
        let bottom = rects[3].max.y + GAP;
        assert_eq!(rows, (bottom / 16.0).ceil() as usize);
        assert_eq!(place(&[], 300.0, 16.0).1, 0);
        // never taller than MAX_HEIGHT
        assert_eq!(fit(vec2(10.0, 2000.0), 300.0).y, MAX_HEIGHT);
    }

    #[test]
    fn recordings_are_known_by_their_names() {
        assert_eq!(SOUNDS, nex_speech::audio::EXTENSIONS);
        assert!(FILMS.iter().all(|f| SOUNDS.contains(f)));
        assert!(is_sound("a/b.OGG#t=5"));
        assert!(!is_sound("a.png") && !is_sound("ogg") && !is_sound("data:audio/x.ogg"));
        assert_eq!(images_of("![[talk 1.mp3]]"), vec!["talk 1.mp3"]);
        assert!(only_picture("![Talk](talk.ogg)"));
    }

    #[test]
    fn links_and_names() {
        assert_eq!(
            markdown_for(Path::new("img/my pic (1).png")),
            "![my pic (1)](img/my%20pic%20%281%29.png)"
        );
        // 2026-12-20 19:48:30
        let secs = 20_807 * 86_400 + 19 * 3600 + 48 * 60 + 30;
        assert_eq!(pasted_stem(secs), "pasted-image-20261220-194830");
        assert!(is_picture(Path::new("a/B.JPG")));
        assert!(!is_picture(Path::new("a/b.md")));
    }

    #[test]
    fn saves_pasted_and_dropped_pictures() {
        let dir = std::env::temp_dir().join(format!("nex-live-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = dir.join("note.md");
        let image = ColorImage::new([3, 2], vec![Color32::RED; 6]);
        let rel = save_pasted(&note, &image, 0).unwrap();
        assert_eq!(rel, PathBuf::from("pasted-image-19700101-000000.png"));
        let saved = image::open(dir.join(&rel)).unwrap();
        assert_eq!((saved.width(), saved.height()), (3, 2));
        // the same second again: a name of its own
        let again = save_pasted(&note, &image, 0).unwrap();
        assert_eq!(again, PathBuf::from("pasted-image-19700101-000000-2.png"));
        // a file beside the note stays where it is; one elsewhere is copied
        assert_eq!(take_dropped(&note, &dir.join(&rel)).unwrap(), rel);
        let outside =
            std::env::temp_dir().join(format!("nex-live-drop-{}.png", std::process::id()));
        std::fs::copy(dir.join(&rel), &outside).unwrap();
        let copied = take_dropped(&note, &outside).unwrap();
        assert!(dir.join(&copied).exists());
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
