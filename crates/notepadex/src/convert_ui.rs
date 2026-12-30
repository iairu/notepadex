//! Beyond Notepad++: File > Export Markdown (Word, EPUB, web page) and
//! Import as Markdown, without Pandoc (`nex-convert`).
//!
//! An export reads the document, fetches the pictures it names as the
//! Markdown Preview does, draws its Mermaid diagrams and writes one file.
//! An import writes a `.md` file, its pictures in a folder beside it, and
//! opens it; in the web app the Markdown opens in a new tab with its
//! pictures inside it.
//!
//! The conversion runs beside the window on the desktop; browsers do it at
//! once.

use crate::app::App;
use crate::md_images::Loader;
use crate::scroll_menu::UiExt as _;
use nex_convert::{Assets, Document, Format, Import};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

pub const CMD_EXPORT_DOCX: i32 = 908_640;
pub const CMD_EXPORT_EPUB: i32 = 908_641;
pub const CMD_EXPORT_HTML: i32 = 908_642;
pub const CMD_IMPORT: i32 = 908_643;

const EXPORTS: [(i32, Format, &str); 3] = [
    (CMD_EXPORT_DOCX, Format::Docx, "Word Document (.docx)"),
    (CMD_EXPORT_EPUB, Format::Epub, "EPUB Book (.epub)"),
    (CMD_EXPORT_HTML, Format::Html, "Web Page (.html)"),
];
const IMPORT_TITLE: &str = "Import as Markdown...";
const IMPORT_TIP: &str = "A Word document, an EPUB book or a web page";

pub fn handles(id: i32) -> bool {
    id == CMD_IMPORT || exports(id)
}

/// The commands that need a Markdown document.
pub fn exports(id: i32) -> bool {
    EXPORTS.iter().any(|(e, _, _)| *e == id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    EXPORTS
        .iter()
        .map(|(id, _, name)| (format!("File: Export Markdown as {name}"), *id))
        .chain([(
            "File: Import as Markdown (Word, EPUB or HTML)".to_string(),
            CMD_IMPORT,
        )])
}

/// The items after File > Export to PDF.
pub fn file_menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    let mut item = |ui: &mut egui::Ui, text: String, id: i32| {
        let mut button = egui::Button::new(text);
        if let Some(s) = app.shortcut_text.get(&id) {
            button = button.shortcut_text(s.as_str());
        }
        let response = ui.add(button);
        if response.clicked() {
            *clicked = Some(id);
        }
        response
    };
    ui.add_enabled_ui(app.command_enabled(CMD_EXPORT_DOCX), |ui| {
        ui.scroll_menu_button("Export Markdown", |ui| {
            for (id, _, name) in EXPORTS {
                item(ui, format!("{name}..."), id);
            }
        });
    });
    item(ui, IMPORT_TITLE.to_string(), CMD_IMPORT).on_hover_text(IMPORT_TIP);
    // a folder of notes as a website (crate::publish)
    let publish = format!("{}...", crate::publish::TITLE);
    item(ui, publish, crate::publish::CMD_PUBLISH);
}

/// What the work beside the window ends with.
enum Done {
    /// The document is read: its pictures are next.
    Read(Document),
    /// The export is written: where, and what could not be put in.
    Written(Result<(String, Vec<String>), String>),
    Imported {
        /// The file's name without its extension.
        stem: String,
        /// Where it is (none in the web app).
        #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
        path: Option<PathBuf>,
        import: Box<Result<Import, String>>,
    },
}

struct Export {
    format: Format,
    /// Where relative pictures are ([`crate::md_images::base_uri`]).
    base: String,
    title: String,
    /// The file to write; a name in the web app.
    target: PathBuf,
    loader: Loader,
    document: Option<Document>,
    /// The pictures still to come.
    waiting: Vec<String>,
    images: HashMap<String, Result<Vec<u8>, String>>,
}

pub struct ConvertUi {
    export: Option<Export>,
    send: Sender<Done>,
    receive: Receiver<Done>,
}

impl Default for ConvertUi {
    fn default() -> Self {
        let (send, receive) = channel();
        ConvertUi {
            export: None,
            send,
            receive,
        }
    }
}

/// Does `work` beside the window, or at once in the web app.
fn start(app: &App, ctx: &egui::Context, work: impl FnOnce() -> Done + Send + 'static) {
    let send = app.convert.send.clone();
    let ctx = ctx.clone();
    let run = move || {
        // a damaged file must not leave the export waiting for ever
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Done::Written(Err("the file could not be converted".into())));
        let _ = send.send(done);
        ctx.request_repaint();
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        // lists and quotes can lie deep in each other
        let spawned = std::thread::Builder::new()
            .name("convert".into())
            .stack_size(32 << 20)
            .spawn(run);
        if let Err(e) = spawned {
            let _ = app.convert.send.send(Done::Written(Err(e.to_string())));
        }
    }
    #[cfg(target_arch = "wasm32")]
    run();
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_IMPORT {
        import(app, ctx);
        return;
    }
    let Some((_, format, _)) = EXPORTS.iter().find(|(e, _, _)| *e == id) else {
        return;
    };
    if !app.command_enabled(id) {
        app.dialogs.message(
            "Export Markdown",
            "Only a Markdown document can be exported as Word, EPUB or a web page. \
             Save it with the extension .md, or pick Markdown as its language.",
        );
        return;
    }
    if app.convert.export.is_some() {
        app.notify(ctx, "An export is still being written");
        return;
    }
    export(app, ctx, *format);
}

fn export(app: &mut App, ctx: &egui::Context, format: Format) {
    let index = app.active.min(app.tabs.len() - 1);
    let tab = &app.tabs[index];
    let name = tab.name();
    let title = match name.rsplit_once('.') {
        Some((stem, _)) if tab.doc.path.is_some() && !stem.is_empty() => stem.to_string(),
        _ => name.clone(),
    };
    let base = crate::cloud::embedded::base(app, index);
    let text = tab.doc.text();
    let file = format!(
        "{}.{}",
        crate::clipper::file_stem(&title, "document"),
        format.extension()
    );
    #[cfg(not(target_arch = "wasm32"))]
    let target = {
        let (kind, title) = match format {
            Format::Docx => ("Word document", "Export as Word Document"),
            Format::Epub => ("EPUB book", "Export as EPUB Book"),
            Format::Html => ("Web page", "Export as Web Page"),
        };
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .set_file_name(&file)
            .add_filter(kind, &[format.extension()]);
        let own = tab.doc.path.as_deref().and_then(|p| p.parent());
        let own = own.map(|p| p.to_path_buf());
        if let Some(dir) = own.or_else(|| crate::file_prefs::dialog_dir(app)) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };
        path
    };
    #[cfg(target_arch = "wasm32")]
    let target = PathBuf::from(file);
    begin(app, ctx, format, text, base, title, target);
}

fn begin(
    app: &mut App,
    ctx: &egui::Context,
    format: Format,
    text: String,
    base: String,
    title: String,
    target: PathBuf,
) {
    app.convert.export = Some(Export {
        format,
        base,
        title,
        target,
        loader: Loader::default(),
        document: None,
        waiting: Vec::new(),
        images: HashMap::new(),
    });
    app.notify(ctx, "Exporting...");
    start(app, ctx, move || {
        Done::Read(nex_convert::markdown::read(&text))
    });
}

/// Each frame: goes on with the export and the import.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    while let Ok(done) = app.convert.receive.try_recv() {
        match done {
            Done::Read(document) => {
                if let Some(e) = &mut app.convert.export {
                    e.waiting = document.image_sources();
                    e.document = Some(document);
                }
            }
            Done::Written(result) => {
                app.convert.export = None;
                written(app, ctx, result);
            }
            Done::Imported { stem, path, import } => match *import {
                Ok(import) => {
                    let dir = path.and_then(|p| p.parent().map(PathBuf::from));
                    finish_import(app, ctx, &stem, dir, import);
                }
                Err(e) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(path) = path {
                        use crate::apart::office::{ask_without, Again};
                        if ask_without(app, &e, Again::Import(path)) {
                            continue;
                        }
                    }
                    app.dialogs.message("Import as Markdown", e);
                }
            },
        }
    }
    let Some(e) = &mut app.convert.export else {
        return;
    };
    let Export {
        base,
        loader,
        images,
        ..
    } = e;
    e.waiting.retain(|src| {
        let uri = crate::md_images::resolve(src, base);
        match loader.bytes_of(ctx, &uri) {
            Some(bytes) => {
                images.insert(src.clone(), bytes);
                false
            }
            None => true,
        }
    });
    if !e.waiting.is_empty() {
        return;
    }
    let Some(document) = e.document.take() else {
        return;
    };
    let images = std::mem::take(&mut e.images);
    let (format, title, target) = (e.format, e.title.clone(), e.target.clone());
    start(app, ctx, move || {
        Done::Written(write(&document, format, &images, &title, &target))
    });
}

fn write(
    document: &Document,
    format: Format,
    images: &HashMap<String, Result<Vec<u8>, String>>,
    title: &str,
    target: &std::path::Path,
) -> Result<(String, Vec<String>), String> {
    let out = nex_convert::export(
        document,
        format,
        &Assets {
            images,
            diagram: &|source| crate::md_mermaid::to_svg(source, false),
            svg_to_png: &svg_to_png,
            to_png: &crate::apart::to_png,
            fallback_title: title,
            now: &utc_now(),
        },
    )?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        nex_core::safe_write::write(target, out.bytes)
            .map_err(|e| format!("{}: {e}", target.display()))?;
        Ok((
            crate::said!("Exported to {}", target.display()),
            out.warnings,
        ))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let name = target.display().to_string();
        crate::platform::download(&name, &out.bytes);
        Ok((crate::said!("{name} downloaded"), out.warnings))
    }
}

/// Tells how the export went.
fn written(app: &mut App, ctx: &egui::Context, result: Result<(String, Vec<String>), String>) {
    const SHOWN: usize = 10;
    match result {
        Ok((note, warnings)) if warnings.is_empty() => app.notify(ctx, note),
        Ok((note, warnings)) => {
            let mut text = format!("{note}.\n\nThis could not be put in:\n");
            for w in warnings.iter().take(SHOWN) {
                let w: String = w.chars().take(200).collect();
                text.push_str(&format!("\n- {w}"));
            }
            if warnings.len() > SHOWN {
                text.push_str(&crate::said!("\n- and {} more", warnings.len() - SHOWN));
            }
            app.dialogs.message("Export Markdown", text);
        }
        Err(e) => app.dialogs.message("Export Markdown", e),
    }
}

pub fn svg_to_png(svg: &[u8], scale: f32) -> Result<Vec<u8>, String> {
    use crate::apart::{How, Scale};
    to_png(&crate::apart::picture(svg, How::svg(Scale::Times(scale)))?.colours())
}

/// `picture` as a PNG file.
pub fn to_png(picture: &egui::ColorImage) -> Result<Vec<u8>, String> {
    let [w, h] = picture.resolution();
    let rgba: Vec<u8> = picture
        .pixels()
        .iter()
        .flat_map(|p| p.to_srgba_unmultiplied())
        .collect();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_raw(w as u32, h as u32, rgba)
        .ok_or("the picture is too large")?
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

/// Now, as `2026-12-22T16:00:00Z`.
fn utc_now() -> String {
    let secs = crate::http_client::now_ms() / 1000;
    let (y, m, d) = crate::commands::civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

// ----- import ----------------------------------------------------------------

/// Asks for a file and reads it.
fn import(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Import as Markdown")
            .add_filter(
                "Word, EPUB and web pages",
                &[
                    "docx", "docm", "dotx", "dotm", "epub", "html", "htm", "xhtml", "xht",
                ],
            )
            .add_filter("All files", &["*"]);
        if let Some(dir) = crate::file_prefs::dialog_dir(app) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            import_path(app, ctx, path);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let send = app.convert.send.clone();
        let ctx = ctx.clone();
        crate::platform::pick_files_for(move |name, bytes| {
            let _ = send.send(Done::Imported {
                stem: stem_of(&name),
                path: None,
                import: Box::new(read(&name, bytes)),
            });
            ctx.request_repaint();
        });
    }
}

fn stem_of(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    crate::clipper::file_stem(stem, "import")
}

/// Reads a file by its name; by what is in it when the name says nothing.
fn read(name: &str, bytes: Vec<u8>) -> Result<Import, String> {
    let format = Format::of_name(name)
        .or_else(|| bytes.starts_with(b"PK").then_some(Format::Docx))
        .or_else(|| {
            bytes
                .starts_with(&[0xd0, 0xcf, 0x11, 0xe0])
                .then_some(Format::Docx)
        })
        .ok_or("Only Word documents (.docx), EPUB books and web pages can be imported.")?;
    crate::apart::office::import(bytes, format).map_err(|e| format!("{name}: {e}"))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn import_path(app: &mut App, ctx: &egui::Context, path: PathBuf) {
    crate::file_prefs::used_path(app, &path);
    app.notify(ctx, "Importing...");
    start(app, ctx, move || {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let dir = path.parent().map(|p| p.to_path_buf());
        let import = std::fs::read(&path)
            .map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|bytes| {
                // a file damaged beyond what the reader knows
                std::panic::catch_unwind(|| read(&name, bytes))
                    .unwrap_or_else(|_| Err(format!("{name}: the file is damaged")))
            })
            .map(|mut import| {
                let dir = dir.clone().unwrap_or_default();
                import.take_pictures(&|p| std::fs::read(dir.join(p)).ok());
                import
            });
        Done::Imported {
            stem: stem_of(&name),
            path: Some(path),
            import: Box::new(import),
        }
    });
}

/// Asks where to put the Markdown, writes it and opens it.
#[cfg(not(target_arch = "wasm32"))]
fn finish_import(
    app: &mut App,
    ctx: &egui::Context,
    stem: &str,
    dir: Option<PathBuf>,
    import: Import,
) {
    let mut dialog = rfd::FileDialog::new()
        .set_title("Save the Markdown As")
        .set_file_name(format!("{stem}.md"))
        .add_filter("Markdown", &["md", "markdown"]);
    if let Some(dir) = dir {
        dialog = dialog.set_directory(dir);
    }
    let Some(target) = dialog.save_file() else {
        return;
    };
    match save_import(&import, &target) {
        Ok(pictures) => {
            app.open_path(&target);
            let note = match pictures {
                0 => crate::said!("Imported as {}", target.display()),
                1 => format!("Imported as {}, with a picture", target.display()),
                n => format!("Imported as {}, with {n} pictures", target.display()),
            };
            app.notify(ctx, note);
        }
        Err(e) => app.dialogs.message("Import as Markdown", e),
    }
}

/// Writes the Markdown to `target` and its pictures to a new folder beside
/// it; returns how many there are.
#[cfg(not(target_arch = "wasm32"))]
fn save_import(import: &Import, target: &std::path::Path) -> Result<usize, String> {
    let told = |p: &std::path::Path, e: std::io::Error| format!("{}: {e}", p.display());
    crate::drives::check(target)?;
    let mut folder = String::new();
    if !import.media.is_empty() {
        let stem = target.file_stem().unwrap_or_default().to_string_lossy();
        let parent = target.parent().unwrap_or(std::path::Path::new(""));
        let mut n = 1;
        let dir = loop {
            folder = match n {
                1 => format!("{stem}-media"),
                n => format!("{stem}-media-{n}"),
            };
            let dir = parent.join(&folder);
            match std::fs::create_dir(&dir) {
                Ok(()) => break dir,
                // never among other files
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
                Err(e) => return Err(told(&dir, e)),
            }
        };
        for (name, bytes) in &import.media {
            let path = dir.join(name);
            nex_core::safe_write::write(&path, bytes).map_err(|e| told(&path, e))?;
        }
    }
    // what an address may not have as it is
    let folder: String = folder
        .chars()
        .map(|c| match c {
            ' ' | '%' | '#' | '?' | '(' | ')' | '<' | '>' | '&' | '"' => {
                format!("%{:02X}", c as u32)
            }
            c => c.to_string(),
        })
        .collect();
    let text = import.to_markdown(&|name| format!("{folder}/{name}"));
    nex_core::safe_write::write(target, text).map_err(|e| told(target, e))?;
    Ok(import.media.len())
}

/// Opens the Markdown in a new tab, its pictures inside it.
#[cfg(target_arch = "wasm32")]
fn finish_import(
    app: &mut App,
    ctx: &egui::Context,
    stem: &str,
    _dir: Option<PathBuf>,
    import: Import,
) {
    use base64::Engine;
    let text = import.to_markdown(&|name| {
        let bytes = import.media.iter().find(|(n, _)| n == name);
        let bytes = bytes.map(|(_, b)| b.as_slice()).unwrap_or_default();
        let mime = nex_convert::picture::Kind::of(bytes).map_or("image/png", |k| k.mime());
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("data:{mime};base64,{data}")
    });
    let mut doc = nex_core::Document::new();
    doc.insert(&text);
    doc.set_caret(0, false);
    doc.path = Some(PathBuf::from(format!("{stem}.md")));
    app.push_opened(doc);
    app.notify(ctx, format!("Imported as {stem}.md"));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn exports_and_imports_with_pictures_and_diagrams() {
        // the files are read in the process
        let _apart = crate::apart::Apart::on();
        let dir = std::env::temp_dir().join(format!("nex-convert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\" fill=\"red\"/></svg>";
        let doc = nex_convert::markdown::read(
            "# Hi\n\n![A box](a%20b.svg)\n\n```mermaid\ngraph TD\n  A --> B\n```\n",
        );
        let base = crate::md_images::base_uri(Some(&dir.join("x.md")));
        std::fs::write(dir.join("a b.svg"), svg).unwrap();
        let ctx = egui::Context::default();
        let loader = Loader::default();
        let images: HashMap<_, _> = doc
            .image_sources()
            .into_iter()
            .map(|s| {
                let uri = crate::md_images::resolve(&s, &base);
                let bytes = loader.bytes_of(&ctx, &uri).unwrap();
                (s, bytes)
            })
            .collect();
        for (_, format, _) in EXPORTS {
            let out = dir.join(format!("out.{}", format.extension()));
            let (_, warnings) = write(&doc, format, &images, "x", &out).unwrap();
            assert!(warnings.is_empty(), "{format:?}: {warnings:?}");
            let import = read(&out.display().to_string(), std::fs::read(&out).unwrap()).unwrap();
            let md = dir.join(format!("my {}.md", format.extension()));
            for turn in ["", "-2"] {
                assert_eq!(save_import(&import, &md).unwrap(), 1, "{format:?}");
                let text = std::fs::read_to_string(&md).unwrap();
                let folder = format!("my%20{}-media{turn}/", format.extension());
                assert!(text.contains(&folder) && text.contains("A box"), "{text}");
                assert!(text.contains("```mermaid\ngraph TD"), "{text}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_time_is_as_the_formats_want_it() {
        let now = utc_now();
        assert_eq!(now.len(), 20, "{now}");
        assert!(now.starts_with("20") && now.ends_with('Z'), "{now}");
    }
}
