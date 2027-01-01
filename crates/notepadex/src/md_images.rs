//! Markdown Preview: pictures. `![alt](src)` and `<img src>` show the
//! picture: a path relative to the document (or an absolute one), a
//! `file://` URL, a web address (`https://`) or a `data:` URL. PNG, JPEG,
//! GIF, WebP, BMP, ICO and SVG. The web app has no folders to read from,
//! so it shows web addresses and `data:` URLs.
//!
//! Pictures of the web and of network servers are loaded only once the user
//! agreed (doc_sources).
//!
//! Also draws SVG (with its text) for the Mermaid diagrams.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use egui::load::{ImageLoadResult, ImageLoader, ImagePoll, LoadError, SizeHint};
use egui::{ColorImage, Context, Vec2};
use resvg::{tiny_skia, usvg};

use crate::apart::{How, Scale};

/// The scheme of the pictures the document names by a path:
/// `nexmd-local://<the document's folder>|<the path as written>`.
pub const LOCAL: &str = "nexmd-local://";
/// The largest picture read or downloaded.
#[cfg(not(target_arch = "wasm32"))]
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The largest texture side a picture is shown at (larger ones are scaled
/// down).
pub const MAX_SIDE: u32 = 4096;

/// What the Markdown viewer puts before a path with no scheme: the folder
/// of the document at `path` (none for a new document).
pub fn base_uri(path: Option<&Path>) -> String {
    if let Some(p) = path {
        crate::doc_sources::opened(p);
    }
    let dir = path
        .and_then(|p| p.parent())
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{LOCAL}{dir}|")
}

/// `%20` and the like, decoded.
pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `C:\x`, `C:/x`, `\\server\x` or `/x`.
pub(crate) fn is_absolute(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/')
        || p.starts_with('\\')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/'))
}

/// The file a local picture's URI names, when the document may read it now
/// (doc_sources).
pub fn local_path(uri: &str) -> Option<PathBuf> {
    named_path(uri).filter(|p| crate::doc_sources::file(p).is_ok())
}

/// The file a local picture's URI names, wherever it is: not to be opened,
/// or even looked for, before doc_sources was asked.
fn named_path(uri: &str) -> Option<PathBuf> {
    if let Some(rest) = uri.strip_prefix(LOCAL) {
        let (dir, rel) = rest.split_once('|')?;
        // the query and the fragment are not part of the file's name
        let rel = rel.split(['?', '#']).next().unwrap_or(rel);
        let rel = percent_decode(rel);
        if rel.is_empty() {
            return None;
        }
        if is_absolute(&rel) {
            return Some(PathBuf::from(rel));
        }
        if dir.is_empty() {
            return None;
        }
        return Some(Path::new(dir).join(rel.trim_start_matches("./")));
    }
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let mut path = percent_decode(rest.split(['?', '#']).next().unwrap_or(rest));
    // file:///C:/x
    let b = path.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        path.remove(0);
    }
    Some(PathBuf::from(path))
}

/// Whether `bytes` (or the name `uri`) is an SVG picture.
pub(crate) fn is_svg(uri: &str, bytes: &[u8]) -> bool {
    let name = uri
        .split(['?', '#'])
        .next()
        .unwrap_or(uri)
        .to_ascii_lowercase();
    if name.ends_with(".svg") || name.starts_with("data:image/svg") {
        return true;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with("<svg")
        || (head.starts_with("<?xml") && head.contains("<svg"))
        || (head.starts_with("<!doctype svg"))
}

static FONTS: OnceLock<usvg::FontdbResolver> = OnceLock::new();

/// Opens the system's fonts for good, while this process may open files
/// (crate::apart).
#[cfg(not(target_arch = "wasm32"))]
pub fn load_fonts() {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    let all: Vec<_> = db.faces().map(|f| f.id).collect();
    for id in all {
        // SAFETY: a font that is overwritten while it is mapped could read
        // as something else. This process has nothing to lose.
        if unsafe { db.make_shared_face_data(id) }.is_none() {
            db.remove_face(id);
        }
    }
    let _ = FONTS.set(usvg::FontdbResolver::new(|| with_own_fonts(db)));
}

/// The fonts SVG text is drawn with: the system's on the desktop, and
/// NotepadEX's own everywhere (the only ones in the web app).
fn font_resolver() -> &'static usvg::FontdbResolver {
    FONTS.get_or_init(|| {
        usvg::FontdbResolver::new(|| {
            #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
            let mut db = usvg::fontdb::Database::new();
            #[cfg(not(target_arch = "wasm32"))]
            if crate::apart::may_load_fonts() {
                db.load_system_fonts();
            }
            with_own_fonts(db)
        })
    })
}

fn with_own_fonts(mut db: usvg::fontdb::Database) -> usvg::fontdb::Database {
    let egui_fonts = egui::FontDefinitions::default();
    for data in egui_fonts.font_data.values() {
        db.load_font_data((*data.font).as_ref().to_vec());
    }
    db.load_font_data(nex_diagram::HAND.to_vec());
    db.load_font_data(crate::symbol_fonts::SYMBOLS.to_vec());
    for file in [
        "KaTeX_SansSerif-Regular.ttf",
        "KaTeX_SansSerif-Bold.ttf",
        "KaTeX_SansSerif-Italic.ttf",
        "KaTeX_Main-Regular.ttf",
        "KaTeX_Main-Bold.ttf",
        "KaTeX_Typewriter-Regular.ttf",
    ] {
        if let Some(bytes) = ratex_katex_fonts::ttf_bytes(file) {
            db.load_font_data(bytes.into_owned());
        }
    }
    // The system may have fonts, and none under the name that stands for one of
    // these: the text would not be drawn at all.
    use usvg::fontdb::{Database, Family, Query};
    type Set = fn(&mut Database, String);
    let own: [(Family, Set, &str); 5] = [
        (
            Family::SansSerif,
            Database::set_sans_serif_family,
            "KaTeX_SansSerif",
        ),
        (Family::Serif, Database::set_serif_family, "KaTeX_Main"),
        (Family::Monospace, Database::set_monospace_family, "Hack"),
        (
            Family::Cursive,
            Database::set_cursive_family,
            "KaTeX_SansSerif",
        ),
        (
            Family::Fantasy,
            Database::set_fantasy_family,
            "KaTeX_SansSerif",
        ),
    ];
    for (family, set, name) in own {
        let query = Query {
            families: &[family],
            ..Query::default()
        };
        if db.query(&query).is_none() {
            set(&mut db, name.into());
        }
    }
    db
}

/// For SVG from anywhere: the pictures inside it are shown when they are
/// `data:` URLs. A path is not followed, as it could lead to a network
/// server (doc_sources).
pub fn no_files() -> usvg::ImageHrefResolver<'static> {
    usvg::ImageHrefResolver {
        resolve_string: Box::new(|_, _, _| None),
        resolve_data: Box::new(|kind, data, options, resolvers| {
            let is_svg = image::guess_format(&data).is_err();
            if is_svg && !std::str::from_utf8(&data).is_ok_and(can_be_parsed) {
                return None;
            }
            usvg::ImageHrefResolver::default_data_resolver()(kind, data, options, resolvers)
        }),
    }
}

/// Parses SVG, with its text laid out in [`font_resolver`]'s fonts.
pub fn parse_svg(bytes: &[u8]) -> Result<usvg::Tree, String> {
    let options = usvg::Options {
        // Drawing needs stack for each level, and the threads have 2 MB.
        max_depth: DEEPEST,
        ..Default::default()
    };
    let resolvers = usvg::Resolvers {
        font: font_resolver(),
        image_href: no_files(),
    };
    let text = std::str::from_utf8(bytes).map_err(|_| "the picture is not in UTF-8")?;
    if !can_be_parsed(text) {
        return Err(crate::native_lang::ui("the picture is damaged or too complex").into_owned());
    }
    // (it fails on some damaged files)
    nex_core::panics::quietly(|| usvg::Tree::from_str(text, &options, &resolvers))
        .ok_or("the picture is damaged")?
        .map_err(|e| e.to_string())
}

/// Whether usvg gets through the SVG `text`. It does not look at how deep
/// texts lie in each other, for which the stack may not suffice. The arcs and
/// dashes of a path of enormous size take gigabytes or for ever.
/// (What is no XML can be parsed: usvg says what is wrong with it.)
fn can_be_parsed(text: &str) -> bool {
    /// The attributes with the sizes of things.
    const SIZES: &[&str] = &[
        "cx",
        "cy",
        "d",
        "dx",
        "dy",
        "height",
        "points",
        "r",
        "rx",
        "ry",
        "width",
        "x",
        "x1",
        "x2",
        "y",
        "y1",
        "y2",
        "transform",
        "patternTransform",
        "gradientTransform",
        "viewBox",
        "font-size",
        "stroke-width",
        "stroke-dasharray",
        "stroke-dashoffset",
    ];
    let options = usvg::roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let Ok(document) = usvg::roxmltree::Document::parse_with_options(text, options) else {
        return true;
    };
    let mut depth = 0u32;
    let mut node = document.root();
    loop {
        if depth > DEEPEST
            || node
                .attributes()
                .any(|a| SIZES.contains(&a.name()) && has_huge_number(a.value()))
        {
            return false;
        }
        // the next one, without a function that calls itself
        if let Some(child) = node.first_child() {
            node = child;
            depth += 1;
            continue;
        }
        loop {
            if let Some(next) = node.next_sibling() {
                node = next;
                break;
            }
            let Some(parent) = node.parent() else {
                return true;
            };
            node = parent;
            depth -= 1;
        }
    }
}

/// Whether one of the numbers in `text` has more than eight digits before
/// its point.
fn has_huge_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        let rest = bytes[from..].iter();
        from + rest.take_while(|b| b.is_ascii_digit()).count()
    };
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() && bytes[at] != b'.' {
            at += 1;
            continue;
        }
        let point = digits(at);
        let whole = text[at..point].trim_start_matches('0').len() as i64;
        at = point;
        if bytes.get(at) == Some(&b'.') {
            at = digits(at + 1);
        }
        let mut power = 0;
        if matches!(bytes.get(at), Some(b'e' | b'E')) {
            let sign = at + 1 + usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
            let end = digits(sign.min(bytes.len()));
            if end > sign {
                // (more digits than fit are a large number too)
                power = text[at + 1..end].parse::<i64>().unwrap_or(i64::MAX / 2);
                at = end;
            }
        }
        if whole + power > 8 {
            return true;
        }
    }
    false
}

/// How deep the elements of an SVG may lie in each other.
const DEEPEST: u32 = 200;

/// Whether resvg can draw `tree` at `scale`. What it can't may end the
/// program, which nothing can catch:
///
/// * It draws a pattern whole, however little of it shows, and memory for one
///   that is millions of points high is not to be had.
/// * With curves that go far beyond the picture it panics, and once more
///   while it cleans up after that.
/// * Patterns in patterns multiply.
fn can_be_drawn(tree: &usvg::Tree, scale: f32) -> bool {
    /// Pixels of a pattern: 64 MB.
    const PATTERN: f32 = (1 << 24) as f32;
    /// Pixels from the picture's corner.
    const FAR: f32 = 1e6;
    const NODES: usize = 1_000_000;

    fn visit(group: &usvg::Group, scale: f32, left: &mut usize) -> bool {
        group.children().iter().all(|node| {
            let Some(less) = left.checked_sub(1) else {
                return false;
            };
            *left = less;
            if let usvg::Node::Path(path) = node {
                let ts = path.abs_transform().post_scale(scale, scale);
                let near = path.data().bounds().transform(ts).is_some_and(|b| {
                    [b.left(), b.top(), b.right(), b.bottom()]
                        .iter()
                        .all(|v| v.abs() <= FAR)
                });
                let paints = [
                    path.fill().map(|f| f.paint()),
                    path.stroke().map(|s| s.paint()),
                ];
                let small = paints.into_iter().flatten().all(|paint| {
                    let usvg::Paint::Pattern(pattern) = paint else {
                        return true;
                    };
                    let (sx, sy) = ts.pre_concat(pattern.transform()).get_scale();
                    let rect = pattern.rect();
                    rect.width() * sx * rect.height() * sy <= PATTERN
                });
                if !near || !small {
                    return false;
                }
            }
            if let usvg::Node::Group(group) = node {
                if !visit(group, scale, left) {
                    return false;
                }
            }
            // patterns, masks, clips and pictures
            let mut good = true;
            node.subroots(|root| good = good && visit(root, scale, left));
            good
        })
    }
    visit(tree.root(), scale, &mut { NODES })
}

/// Draws `tree` `scale` times its size. The image's source size is the
/// SVG's own (in points).
pub fn rasterize_svg(tree: &usvg::Tree, scale: f32) -> Result<ColorImage, String> {
    let size = tree.size();
    let mut scale = scale.max(0.01);
    let longest = size.width().max(size.height()) * scale;
    if longest > MAX_SIDE as f32 {
        scale *= MAX_SIDE as f32 / longest;
    }
    let w = (size.width() * scale).round().max(1.0) as u32;
    let h = (size.height() * scale).round().max(1.0) as u32;
    if !can_be_drawn(tree, scale) {
        return Err(crate::native_lang::ui("the picture is damaged or too complex").into_owned());
    }
    let mut pixmap =
        tiny_skia::Pixmap::new(w, h).ok_or_else(|| "the picture is too large".to_string())?;
    // (resvg fails on some damaged files)
    nex_core::panics::quietly(|| {
        resvg::render(
            tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        )
    })
    .ok_or("the picture is damaged")?;
    Ok(
        ColorImage::from_rgba_premultiplied([w as usize, h as usize], pixmap.data())
            .with_source_size(Vec2::new(size.width(), size.height())),
    )
}

fn decode_svg(bytes: &[u8], hint: SizeHint) -> Result<ColorImage, String> {
    let scale = match hint {
        SizeHint::Scale(s) => Scale::Times(s.into_inner()),
        SizeHint::Width(px) => Scale::Width(px as f32),
        SizeHint::Height(px) => Scale::Height(px as f32),
        SizeHint::Size { width, height, .. } => Scale::Within(width as f32, height as f32),
    };
    crate::apart::picture(bytes, How::svg(scale)).map(|i| i.colours())
}

fn decode_raster(bytes: &[u8]) -> Result<ColorImage, String> {
    let image = crate::apart::picture(bytes, How::within(MAX_SIDE))?.colours();
    // (shown at the size it has now)
    let [w, h] = image.resolution();
    Ok(image.with_source_size(Vec2::new(w as f32, h as f32)))
}

/// The bytes of a `data:` URL.
fn data_url(uri: &str) -> Result<Vec<u8>, String> {
    let rest = uri.strip_prefix("data:").ok_or("not a data URL")?;
    let (meta, data) = rest.split_once(',').ok_or("a data URL with no data")?;
    if meta.ends_with(";base64") {
        use base64::Engine;
        let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean.trim_end_matches('='))
            .or_else(|_| {
                base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.trim_end_matches('='))
            })
            .map_err(|e| e.to_string())
    } else {
        Ok(percent_decode(data).into_bytes())
    }
}

/// A decoded picture, or why it can't be. Empty while it is being decoded.
type Decoded = Arc<OnceLock<Result<Arc<ColorImage>, String>>>;

/// How long the window waits for a picture. Most are there by then, and the
/// page does not jump.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(60);

#[derive(Clone)]
enum Bytes {
    Pending,
    Ready(Arc<[u8]>),
    Failed(String),
}

/// Loads the preview's pictures (the [`LOCAL`], `file:`, `http(s):` and
/// `data:` URIs) and decodes them.
#[derive(Default)]
pub struct Loader {
    bytes: Arc<Mutex<HashMap<String, Bytes>>>,
    images: Mutex<HashMap<(String, SizeHint), Decoded>>,
    drawings: Drawings,
}

/// The pictures that were drawn by hand (crate::ink), and whether they are
/// shown on a dark page.
#[derive(Clone, Default)]
struct Drawings(Arc<Mutex<(std::collections::HashSet<String>, bool)>>);

impl Drawings {
    fn id() -> egui::Id {
        egui::Id::unique("md_images_drawings")
    }
}

/// Whether the picture `uri`, once it is loaded, was drawn by hand
/// (crate::ink).
pub fn is_drawing(ctx: &Context, uri: &str) -> bool {
    ctx.data(|d| d.get_temp::<Drawings>(Drawings::id()))
        .is_some_and(|d| d.0.lock().unwrap().0.contains(uri))
}

/// Once a frame: a page that turned dark or light shows drawings anew,
/// whose colour goes with it.
pub fn frame(ctx: &Context) {
    let Some(d) = ctx.data(|d| d.get_temp::<Drawings>(Drawings::id())) else {
        return;
    };
    let dark = ctx.global_style().visuals.dark_mode;
    let old: Vec<String> = {
        let mut d = d.0.lock().unwrap();
        if std::mem::replace(&mut d.1, dark) == dark {
            return;
        }
        d.0.iter().cloned().collect()
    };
    old.iter().for_each(|uri| ctx.forget_image(uri));
}

impl Loader {
    pub const ID: &'static str = concat!(module_path!(), "::Loader");

    fn handles(uri: &str) -> bool {
        uri.starts_with(LOCAL)
            || uri.starts_with("file://")
            || uri.starts_with("http://")
            || uri.starts_with("https://")
            || uri.starts_with("data:")
    }

    /// The bytes behind `uri`, or why there are none; `None` while they are
    /// downloading (it repaints when they are there).
    pub fn bytes_of(&self, ctx: &Context, uri: &str) -> Option<Result<Vec<u8>, String>> {
        if !Self::handles(uri) {
            return Some(Err("not a kind of address pictures are read from".into()));
        }
        match self.fetch(ctx, uri) {
            Bytes::Pending => None,
            Bytes::Ready(b) => Some(Ok(b.to_vec())),
            Bytes::Failed(e) => Some(Err(e)),
        }
    }

    /// The bytes of a file; None while its drive takes long.
    #[cfg(not(target_arch = "wasm32"))]
    fn read_aside(&self, ctx: &Context, uri: &str) -> Option<Result<Vec<u8>, String>> {
        let Some(path) = local_path(uri) else {
            return Some(read_local(uri));
        };
        let mut bytes = self.bytes.lock().unwrap();
        bytes.insert(uri.to_string(), Bytes::Pending);
        drop(bytes);
        let (into, ctx) = (self.bytes.clone(), ctx.clone());
        let (asked, name) = (uri.to_string(), uri.to_string());
        let late = move |read: Result<Vec<u8>, String>| {
            let read = match read {
                Ok(v) => Bytes::Ready(v.into()),
                Err(e) => Bytes::Failed(e),
            };
            into.lock().unwrap().insert(name, read);
            ctx.request_repaint();
        };
        crate::drives::ask_or_later(&path, move || read_local(&asked), late)
    }

    /// The bytes behind `uri`: read now, or downloading.
    fn fetch(&self, ctx: &Context, uri: &str) -> Bytes {
        if let Some(b) = self.bytes.lock().unwrap().get(uri) {
            return b.clone();
        }
        let now = if uri.starts_with("data:") {
            Some(data_url(uri))
        } else if uri.starts_with("http://") || uri.starts_with("https://") {
            // (not kept: the user can agree later)
            if let Err(e) = crate::doc_sources::web(uri) {
                return Bytes::Failed(e);
            }
            self.bytes
                .lock()
                .unwrap()
                .insert(uri.to_string(), Bytes::Pending);
            download(ctx.clone(), uri.to_string(), self.bytes.clone());
            None
        } else {
            // the web app: being read, or its folder is not open (yet)
            #[cfg(target_arch = "wasm32")]
            if let Some(path) = local_path(uri) {
                use nex_core::fs;
                if fs::covers(&path)
                    && (crate::platform::web_fs::locked(&path)
                        || fs::scanning()
                        || fs::read(&path).is_err_and(|e| fs::is_pending(&e)))
                {
                    return Bytes::Pending;
                } else if nex_sync::host::Host::embedded_file(&path).is_some() {
                    // (what comes from the cloud is read below)
                } else if !fs::covers(&path) {
                    // (not kept: the folder can be opened later)
                    return Bytes::Failed(read_local(uri).err().unwrap_or_default());
                }
            }
            if let Some(Err(e)) = named_path(uri).map(|p| crate::doc_sources::file(&p)) {
                return Bytes::Failed(e);
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.read_aside(ctx, uri)
            }
            #[cfg(target_arch = "wasm32")]
            Some(read_local(uri))
        };
        match now {
            Some(result) => {
                let b = match result {
                    Ok(v) => Bytes::Ready(v.into()),
                    Err(e) => Bytes::Failed(e),
                };
                self.bytes
                    .lock()
                    .unwrap()
                    .insert(uri.to_string(), b.clone());
                b
            }
            None => Bytes::Pending,
        }
    }
}

fn read_local(uri: &str) -> Result<Vec<u8>, String> {
    let path = local_path(uri)
        .ok_or_else(|| "Save the document to show pictures by a relative path".to_string())?;
    #[cfg(target_arch = "wasm32")]
    if let Some(arrived) = nex_sync::host::Host::embedded_file(&path) {
        arrived.ok_or_else(|| "This picture has not arrived from the cloud".to_string())
    } else if !nex_core::fs::covers(&path) {
        Err("Open the folder of the document to show its pictures, or use a web address".into())
    } else {
        nex_core::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.len() > MAX_BYTES {
            return Err(format!("{}: too large", path.display()));
        }
        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

type Shared = Arc<Mutex<HashMap<String, Bytes>>>;

#[cfg(not(target_arch = "wasm32"))]
fn download(ctx: Context, url: String, into: Shared) {
    std::thread::spawn(move || {
        let result = (|| {
            let resp = ureq::AgentBuilder::new()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .get(&url)
                .set("User-Agent", "NotepadEX")
                .call()
                .map_err(|e| e.to_string())?;
            let mut body = Vec::new();
            use std::io::Read;
            resp.into_reader()
                .take(MAX_BYTES)
                .read_to_end(&mut body)
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(body)
        })();
        let b = match result {
            Ok(v) => Bytes::Ready(v.into()),
            Err(e) => Bytes::Failed(e),
        };
        into.lock().unwrap().insert(url, b);
        ctx.request_repaint();
    });
}

#[cfg(target_arch = "wasm32")]
fn download(ctx: Context, url: String, into: Shared) {
    use wasm_bindgen::JsCast;
    wasm_bindgen_futures::spawn_local(async move {
        let result = async {
            let window = web_sys::window().ok_or("no window")?;
            let resp = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(&url))
                .await
                .map_err(|_| {
                    "the picture could not be downloaded (blocked by the site?)".to_string()
                })?;
            let resp: web_sys::Response = resp.dyn_into().map_err(|_| "no response".to_string())?;
            if !resp.ok() {
                return Err(format!("HTTP {}", resp.status()));
            }
            let buf = resp.array_buffer().map_err(|_| "no body".to_string())?;
            let buf = wasm_bindgen_futures::JsFuture::from(buf)
                .await
                .map_err(|_| "the download failed".to_string())?;
            Ok::<_, String>(js_sys::Uint8Array::new(&buf).to_vec())
        }
        .await;
        let b = match result {
            Ok(v) => Bytes::Ready(v.into()),
            Err(e) => Bytes::Failed(e),
        };
        into.lock().unwrap().insert(url, b);
        ctx.request_repaint();
    });
}

impl ImageLoader for Loader {
    fn id(&self) -> &str {
        Self::ID
    }

    fn load(&self, ctx: &Context, uri: &str, size_hint: SizeHint) -> ImageLoadResult {
        if !Self::handles(uri) {
            return Err(LoadError::NotSupported);
        }
        let bytes = match self.fetch(ctx, uri) {
            Bytes::Pending => return Ok(ImagePoll::Pending { size: None }),
            Bytes::Failed(e) => return Err(LoadError::Loading(e)),
            Bytes::Ready(b) => b,
        };
        let svg = is_svg(uri, &bytes);
        let drawn = svg && crate::ink::drawing::is_drawing(&bytes);
        let dark = drawn && {
            let mut d = self.drawings.0.lock().unwrap();
            d.0.insert(uri.to_string());
            d.1
        };
        // a raster picture is the same at every size
        let key = (
            uri.to_string(),
            if svg { size_hint } else { SizeHint::default() },
        );
        let decode = move |bytes: &[u8]| {
            if dark {
                decode_svg(&crate::ink::drawing::for_dark(bytes), size_hint)
            } else if svg {
                decode_svg(bytes, size_hint)
            } else {
                decode_raster(bytes)
            }
            .map(Arc::new)
        };
        let (place, new, others) = {
            let mut images = self.images.lock().unwrap();
            let others = images.values().any(|i| i.get().is_none());
            let new = !images.contains_key(&key);
            (images.entry(key).or_default().clone(), new, others)
        };
        if new {
            #[cfg(target_arch = "wasm32")]
            {
                let _ = others;
                let _ = place.set(decode(&bytes));
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let (done, wait) = std::sync::mpsc::channel::<()>();
                let (place, ctx) = (place.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = place.set(decode(&bytes));
                    drop(done);
                    ctx.request_repaint();
                });
                // one at a time: a page can have many
                if cfg!(test) {
                    let _ = wait.recv();
                } else if !others {
                    let _ = wait.recv_timeout(PATIENCE);
                }
            }
        }
        match place.get() {
            None => Ok(ImagePoll::Pending { size: None }),
            Some(Ok(image)) => Ok(ImagePoll::Ready {
                image: image.clone(),
            }),
            Some(Err(e)) => Err(LoadError::Loading(e.clone())),
        }
    }

    fn forget(&self, uri: &str) {
        self.bytes.lock().unwrap().remove(uri);
        self.images.lock().unwrap().retain(|(u, _), _| u != uri);
    }

    fn forget_all(&self) {
        self.bytes.lock().unwrap().clear();
        self.images.lock().unwrap().clear();
    }

    fn byte_size(&self) -> usize {
        let bytes: usize = self
            .bytes
            .lock()
            .unwrap()
            .values()
            .map(|b| match b {
                Bytes::Ready(b) => b.len(),
                _ => 0,
            })
            .sum();
        let images: usize = self
            .images
            .lock()
            .unwrap()
            .values()
            .map(|i| match i.get() {
                Some(Ok(i)) => i.pixels().len() * 4,
                _ => 0,
            })
            .sum();
        bytes + images
    }

    fn has_pending(&self) -> bool {
        self.bytes
            .lock()
            .unwrap()
            .values()
            .any(|b| matches!(b, Bytes::Pending))
            || (self.images.lock().unwrap().values()).any(|i| i.get().is_none())
    }
}

/// Puts the loader in `ctx`, once.
pub fn install(ctx: &Context) {
    if !ctx.is_loader_installed(Loader::ID) {
        let loader = Loader::default();
        loader.drawings.0.lock().unwrap().1 = ctx.global_style().visuals.dark_mode;
        ctx.data_mut(|d| d.insert_temp(Drawings::id(), loader.drawings.clone()));
        let loader = Arc::new(loader);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(Loader::ID), loader.clone()));
        ctx.add_image_loader(loader);
    }
}

/// How many bytes [`free`] can let go of.
#[cfg(test)]
pub fn kept(ctx: &Context) -> usize {
    let loader = ctx.data(|d| d.get_temp::<Arc<Loader>>(egui::Id::unique(Loader::ID)));
    loader.map_or(0, |l| l.byte_size())
}

/// Lets go of the files of the pictures, and of the pictures as they were
/// read. What was shown of them stays: egui has it as textures.
#[cfg(not(target_arch = "wasm32"))]
pub fn free(ctx: &Context) {
    let Some(loader) = ctx.data(|d| d.get_temp::<Arc<Loader>>(egui::Id::unique(Loader::ID))) else {
        return;
    };
    let mut bytes = loader.bytes.lock().unwrap();
    bytes.retain(|_, b| !matches!(b, Bytes::Ready(_)));
    drop(bytes);
    // (one that is being read is waited for)
    let mut images = loader.images.lock().unwrap();
    images.retain(|_, i| !matches!(i.get(), Some(Ok(_))));
}

/// The pictures of an HTML block: each `<img>`'s `src`, `width` and `alt`.
pub fn html_images(html: &str) -> Vec<(String, Option<f32>, String)> {
    static IMG: OnceLock<fancy_regex::Regex> = OnceLock::new();
    static ATTR: OnceLock<fancy_regex::Regex> = OnceLock::new();
    let img = IMG.get_or_init(|| fancy_regex::Regex::new(r"(?is)<img\b([^>]*)>").unwrap());
    let attr = ATTR.get_or_init(|| {
        fancy_regex::Regex::new(r#"(?is)\b([a-z-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#)
            .unwrap()
    });
    let mut out = Vec::new();
    for cap in img.captures_iter(html).flatten() {
        let attrs = cap.get(1).map_or("", |m| m.as_str());
        let (mut src, mut width, mut alt) = (None, None, String::new());
        for a in attr.captures_iter(attrs).flatten() {
            let name = a.get(1).map_or("", |m| m.as_str()).to_ascii_lowercase();
            let value = a
                .get(2)
                .or(a.get(3))
                .or(a.get(4))
                .map_or("", |m| m.as_str())
                .to_string();
            match name.as_str() {
                "src" => src = Some(value),
                "width" => width = value.trim_end_matches("px").trim().parse::<f32>().ok(),
                "alt" => alt = value,
                _ => {}
            }
        }
        if let Some(src) = src {
            out.push((src, width, alt));
        }
    }
    out
}

/// A `<video>` or `<audio>` of HTML.
#[derive(Debug, Clone, PartialEq)]
pub struct HtmlMedia {
    pub src: String,
    pub width: Option<f32>,
}

/// The `<video>` or `<audio>` that `html` is, and nothing else: its `src`,
/// or that of its first `<source>` which can be played.
pub fn html_media(html: &str) -> Option<HtmlMedia> {
    static MEDIA: OnceLock<fancy_regex::Regex> = OnceLock::new();
    let html = html.trim();
    if !html.starts_with('<') {
        return None;
    }
    let media = MEDIA.get_or_init(|| {
        fancy_regex::Regex::new(
            r"(?is)\A<(video|audio)(\s[^>]*)?>((?:(?!<(?:video|audio)\b).)*)</\1\s*>\z",
        )
        .unwrap()
    });
    let cap = media.captures(html).ok()??;
    let part = |i: usize| cap.get(i).map_or("", |m| m.as_str());
    // (their attributes are those of a picture)
    let of = |attrs: &str| html_images(&format!("<img {attrs}>")).into_iter().next();
    let width = {
        // without a `src` it is no picture: one is put in
        let all = format!("src=\"\" {}", part(2));
        of(&all).and_then(|i| i.1)
    };
    let own = of(part(2)).map(|i| i.0).filter(|s| !s.is_empty());
    let src = own.or_else(|| {
        let mut sources = html_images(
            &part(3)
                .replace("<source", "<img")
                .replace("<SOURCE", "<img"),
        );
        let known = sources
            .iter()
            .position(|s| crate::live_images::is_sound(&s.0));
        (!sources.is_empty()).then(|| sources.swap_remove(known.unwrap_or(0)).0)
    })?;
    Some(HtmlMedia { src, width })
}

/// The URI the viewer would give `src`, with `base` before a bare path.
pub fn resolve(src: &str, base: &str) -> String {
    if src.contains("://") || src.starts_with("data:") {
        src.to_string()
    } else {
        format!("{base}{src}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A system that has some fonts, and none that stands for `sans-serif`:
    /// the text of a drawing is still drawn.
    #[test]
    fn text_is_drawn_whatever_fonts_the_system_has() {
        use usvg::fontdb::{Database, Family, Query};
        let mut some = Database::new();
        some.load_font_data(nex_diagram::HAND.to_vec());
        let db = with_own_fonts(some);
        for family in [
            Family::SansSerif,
            Family::Serif,
            Family::Monospace,
            Family::Cursive,
            Family::Fantasy,
        ] {
            let query = Query {
                families: &[family],
                ..Query::default()
            };
            assert!(db.query(&query).is_some(), "{family:?}");
        }
    }

    #[test]
    fn local_paths() {
        let base = format!("{LOCAL}/home/me/notes|");
        assert_eq!(
            named_path(&format!("{base}img/a%20b.png?raw=1")),
            Some(PathBuf::from("/home/me/notes/img/a b.png"))
        );
        assert_eq!(
            named_path(&format!("{base}./a.png")),
            Some(PathBuf::from("/home/me/notes/a.png"))
        );
        assert_eq!(
            named_path(&format!("{base}/abs/a.png")),
            Some(PathBuf::from("/abs/a.png"))
        );
        assert_eq!(
            named_path(&format!("{LOCAL}C:\\Docs|C:\\Pics\\a.png")),
            Some(PathBuf::from("C:\\Pics\\a.png"))
        );
        assert_eq!(named_path(&format!("{LOCAL}|a.png")), None);
        assert_eq!(
            named_path("file:///C:/Pics/a.png"),
            Some(PathBuf::from("C:/Pics/a.png"))
        );
        assert_eq!(
            named_path("file:///tmp/a.png"),
            Some(PathBuf::from("/tmp/a.png"))
        );
    }

    #[test]
    fn data_urls() {
        assert_eq!(data_url("data:text/plain;base64,aGk=").unwrap(), b"hi");
        assert_eq!(data_url("data:image/svg+xml,%3Csvg%3E").unwrap(), b"<svg>");
    }

    #[test]
    fn html_img_tags() {
        let imgs = html_images(
            r#"<p align="center"><img src="logo.png" width="120" alt='Logo'><IMG SRC=x.svg></p>"#,
        );
        assert_eq!(
            imgs,
            vec![
                ("logo.png".to_string(), Some(120.0), "Logo".to_string()),
                ("x.svg".to_string(), None, String::new()),
            ]
        );
    }

    #[test]
    fn html_video_tags() {
        let media = |h: &str| html_media(h).map(|m| (m.src, m.width));
        let is = |src: &str, width| Some((src.to_string(), width));
        assert_eq!(
            media(r#"<video src="a b.mp4" width="400" controls></video>"#),
            is("a b.mp4", Some(400.0))
        );
        assert_eq!(
            media("<VIDEO controls width=200px>\n<source src='a.avi'>\n<source src=a.webm type=video/webm>\nNo.</VIDEO>"),
            is("a.webm", Some(200.0))
        );
        assert_eq!(media("<audio src=a.ogg></audio>"), is("a.ogg", None));
        assert_eq!(media("<video controls></video>"), None);
        assert_eq!(media("<videos src=a.mp4></videos>"), None);
        assert_eq!(media("<video src=a.mp4></video> and more"), None);
        assert_eq!(
            media("<video src=a.mp4></video><video src=b.mp4></video>"),
            None
        );
    }

    #[test]
    fn decodes_png_and_svg() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let img = decode_raster(&png).unwrap();
        assert_eq!(img.resolution(), [3, 2]);

        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="red"/><text x="1" y="9" font-size="8">Hi</text></svg>"#;
        assert!(is_svg("x", svg));
        let img = decode_svg(svg, SizeHint::Scale(2.0.into())).unwrap();
        assert_eq!(img.resolution(), [40, 20]);
        assert_eq!(img.source_size(), Vec2::new(20.0, 10.0));
    }

    #[test]
    fn loads_a_local_file() {
        let dir = std::env::temp_dir().join(format!("nexmd-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        std::fs::write(dir.join("pic.png"), &png).unwrap();
        let ctx = Context::default();
        let loader = Loader::default();
        let uri = format!("{}pic.png", base_uri(Some(&dir.join("doc.md"))));
        match loader.load(&ctx, &uri, SizeHint::default()) {
            Ok(ImagePoll::Ready { image }) => assert_eq!(image.resolution(), [4, 4]),
            other => panic!("{:?}", other.err()),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pictures_elsewhere_are_not_loaded() {
        let ctx = Context::default();
        let loader = Loader::default();
        let base = base_uri(Some(Path::new("/home/me/notes/a.md")));
        for src in [
            "https://example.com/a.png",
            "//evil/s/a.png",
            "%5C%5Cevil%5Cs%5Ca.png",
            ".///evil/s/a.png",
            "file:////evil/s/a.png",
            // a folder the document made up
            "nexmd-local:////evil/s|/a.png",
            "nexmd-local:////evil/s|a.png",
        ] {
            let uri = resolve(src, &base);
            match loader.bytes_of(&ctx, &uri) {
                Some(Err(e)) => assert!(e.starts_with("Not loaded") || src.ends_with("|/a.png")),
                _ => panic!("{src}"),
            }
        }
    }

    #[test]
    fn svg_reads_no_files() {
        let file = std::env::temp_dir().join(format!("nexmd-href-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .save(&file)
            .unwrap();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image href="{}" width="8" height="8"/></svg>"#,
            file.display()
        );
        let image = decode_svg(svg.as_bytes(), SizeHint::Scale(1.0.into())).unwrap();
        assert!(image.pixels().iter().all(|p| p.a() == 0));
        let _ = std::fs::remove_file(&file);
    }

    /// Found by the tests with damaged files (crate::damaged).
    #[test]
    fn damaged_svg_is_refused() {
        let svg = |inside: &str| {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\">{inside}</svg>"
            )
        };
        let pattern = |height: &str| {
            svg(&format!(
                "<pattern id=\"p\" width=\"4\" height=\"{height}\" patternUnits=\"userSpaceOnUse\"><circle r=\"1\"/></pattern><rect width=\"9\" height=\"9\" fill=\"url(#p)\"/>"
            ))
        };
        let path = |d: &str| svg(&format!("<path d=\"{d}\" stroke=\"red\"/>"));
        let nested = |deep| {
            let (open, close) = ("<a>".repeat(deep), "</a>".repeat(deep));
            svg(&format!("<text y=\"9\">H{open}i{close}</text>"))
        };
        let draws = |svg: String| {
            let tree = parse_svg(svg.as_bytes())?;
            rasterize_svg(&tree, 1.0).map(|_| ())
        };
        let mut wrong = Vec::new();
        for (name, svg, good) in [
            ("a pattern", pattern("4"), true),
            ("a pattern of 32 million rows", pattern("32000000"), false),
            ("one of 2 billion", pattern("2147483648"), false),
            ("a path", path("M1 1 C1 2 3 4 5 6 A3 3 0 0 1 9 9 Z"), true),
            ("one far away", path("M1 1 C1 2 3 4 5 4294967295 Z"), false),
            ("an enormous arc", path("M1 1 A7e70 3 0 0 1 9 9 Z"), false),
            ("texts in each other", nested(50), true),
            ("20,000 of them", nested(20_000), false),
        ] {
            let drawn = draws(svg);
            if drawn.is_ok() != good {
                wrong.push(format!("{name}: {drawn:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Its numbers without a unit once took time for all the text before them.
    #[test]
    fn large_style_sheets_are_read_quickly() {
        let rules: String = (0..8000)
            .map(|i| {
                format!(".c{i}{{fill:#231f20;stroke-width:1;opacity:.5;stroke-miterlimit:10}}\n")
            })
            .collect();
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><style>{rules}</style><rect class=\"c7\" width=\"9\" height=\"9\"/></svg>"
        );
        let start = std::time::Instant::now();
        let tree = parse_svg(svg.as_bytes()).unwrap();
        let took = start.elapsed();
        assert!(took.as_secs() < 5, "{took:?}");
        // and the rules are followed
        let image = rasterize_svg(&tree, 1.0).unwrap();
        let alpha = image.pixels()[image.width() * 2 + 2].a();
        assert!((100..160).contains(&alpha), "{alpha}");
    }

    /// Each character once took time for all those before it.
    #[test]
    fn long_texts_are_read_quickly() {
        let text = "Hello \u{5e9}\u{5dc}\u{5d5}\u{5dd} ".repeat(5000);
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><text y=\"9\">{text}</text></svg>"
        );
        // (the fonts are loaded before the clock starts)
        parse_svg(svg.replace(&text, "a").as_bytes()).unwrap();
        let start = std::time::Instant::now();
        parse_svg(svg.as_bytes()).unwrap();
        let took = start.elapsed();
        assert!(took.as_secs() < 8, "{took:?}");
    }

    #[test]
    fn huge_numbers_are_seen() {
        for good in [
            "",
            "1 2.5,-3e2",
            "12345678",
            "00000000001",
            "a1 1 0 01100 5",
            "1em",
            ".5",
        ] {
            assert!(!has_huge_number(good), "{good}");
        }
        for huge in ["123456789", "M1 1e9", "-1.5E+30", "1e99999999999999999999"] {
            assert!(has_huge_number(huge), "{huge}");
        }
    }
}
