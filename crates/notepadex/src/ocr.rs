//! Beyond Notepad++: the text of a picture (OCR), as in the Windows
//! Snipping Tool's "Text actions" and macOS Live Text. In the image viewer
//! "Copy Text" (Image: Copy Text from Picture) puts the text of the
//! picture on the clipboard and "Image: Open Text from Picture in New Tab"
//! opens it in a new document; a screenshot pasted into a document (Ctrl+V
//! with a picture and no text on the clipboard) is pasted as its text, as
//! is Edit > Paste Text from Picture (OCR).
//!
//! The text is read by ocrs, an OCR engine written in Rust (on the rten
//! neural network runtime): no Tesseract or other program to install. Its
//! two models (12 MB, Latin script) are downloaded the first time into the
//! settings folder's `ocr` folder. The web app has no OCR.

use crate::app::App;
use egui::ColorImage;
use std::sync::{Arc, Mutex};

pub const CMD_OCR_COPY: i32 = 900_870;
pub const CMD_OCR_NEW_TAB: i32 = 900_871;
pub const CMD_OCR_PASTE: i32 = 900_872;

pub const COPY_TITLE: &str = "Copy Text from Picture (OCR)";
pub const NEW_TAB_TITLE: &str = "Open Text from Picture in New Tab (OCR)";
pub const PASTE_TITLE: &str = "Paste Text from Picture (OCR)";

/// Where the models are downloaded from (the ocrs project's own), and the
/// SHA-256 each must have.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const MODELS: [(&str, &str, &str); 2] = [
    (
        "text-detection.onnx",
        "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx",
        "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
    ),
    (
        "text-recognition.onnx",
        "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx",
        "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5",
    ),
];

pub fn handles(id: i32) -> bool {
    (CMD_OCR_COPY..=CMD_OCR_PASTE).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("Image: Copy Text from Picture (OCR)", CMD_OCR_COPY),
        (
            "Image: Open Text from Picture in New Tab (OCR)",
            CMD_OCR_NEW_TAB,
        ),
        ("Edit: Paste Text from Picture (OCR)", CMD_OCR_PASTE),
    ]
    .into_iter()
    .filter(|_| !crate::platform::IS_WEB)
    .map(|(t, id)| (t.to_string(), id))
}

/// Where the text read goes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Clipboard,
    NewTab,
    /// At the caret of the tab with this id.
    Insert(u64),
}

/// A picture read: where its text goes, and the text.
type Done = (Target, Result<String, String>);

/// The pictures being read.
#[derive(Default)]
pub struct Ocr {
    /// How many are being read.
    running: usize,
    inbox: Arc<Mutex<Vec<Done>>>,
}

impl Ocr {
    /// Whether a picture is being read.
    pub fn busy(&self) -> bool {
        self.running > 0
    }
}

/// The pixels of `image` on white (a transparent screenshot's text is
/// black on nothing), three bytes a pixel.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn rgb_on_white(image: &ColorImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(image.pixels().len() * 3);
    for p in image.pixels() {
        // premultiplied: what is not covered is white
        let rest = 255 - p.a();
        out.extend([
            p.r().saturating_add(rest),
            p.g().saturating_add(rest),
            p.b().saturating_add(rest),
        ]);
    }
    out
}

/// The text of the OCR, tidied: no blank lines at either end, no spaces
/// at the ends of lines.
pub fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let first = lines.iter().position(|l| !l.is_empty());
    let last = lines.iter().rposition(|l| !l.is_empty());
    match (first, last) {
        (Some(a), Some(b)) => lines[a..=b].join("\n"),
        _ => String::new(),
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "Text from pictures (OCR) is in the desktop app");
        return;
    }
    if app.tabs.is_empty() {
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    match id {
        CMD_OCR_COPY | CMD_OCR_NEW_TAB => {
            let Some(format) = app.tabs[index]
                .doc
                .path
                .as_deref()
                .and_then(crate::image_view::format_of)
            else {
                app.notify(ctx, "The document is not a picture the viewer opens");
                return;
            };
            let (bytes, ctx) = (crate::image_view::source(app, index), ctx.clone());
            let read = move || {
                let decode = |b: Vec<u8>| crate::image_view::decode(&b, format).map(|(i, _)| i);
                bytes().and_then(decode)
            };
            crate::opening::aside(app, read, move |app, picture| match picture {
                Ok(image) => {
                    let target = if id == CMD_OCR_COPY {
                        Target::Clipboard
                    } else {
                        Target::NewTab
                    };
                    start(app, &ctx, Arc::new(image), target);
                }
                Err(e) => app.notify(&ctx, format!("The picture could not be read: {e}")),
            });
        }
        CMD_OCR_PASTE => match clipboard_picture() {
            Some(image) => {
                let tab = app.tabs[crate::views::document_index(app, index)].id;
                start(app, ctx, Arc::new(image), Target::Insert(tab));
            }
            None => app.notify(ctx, "There is no picture on the clipboard"),
        },
        _ => {}
    }
}

/// The picture on the clipboard.
#[cfg(not(target_arch = "wasm32"))]
fn clipboard_picture() -> Option<ColorImage> {
    let image = arboard::Clipboard::new().ok()?.get_image().ok()?;
    if image.width * image.height * 4 != image.bytes.len() {
        return None;
    }
    Some(ColorImage::from_rgba_unmultiplied(
        [image.width, image.height],
        &image.bytes,
    ))
}

#[cfg(target_arch = "wasm32")]
fn clipboard_picture() -> Option<ColorImage> {
    None
}

/// Reads `image` on a thread; its text goes to `target`.
fn start(app: &mut App, ctx: &egui::Context, image: Arc<ColorImage>, target: Target) {
    let note = if models_present() {
        "Reading the text in the picture…"
    } else {
        "Downloading the OCR models (12 MB, once), then reading the text in the picture…"
    };
    app.notify(ctx, note);
    app.ocr.running += 1;
    let inbox = app.ocr.inbox.clone();
    let ctx = ctx.clone();
    let job = move || {
        let text = read_text(&image).map(|t| tidy(&t));
        if let Ok(mut inbox) = inbox.lock() {
            inbox.push((target, text));
        }
        ctx.request_repaint();
    };
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(job);
    #[cfg(target_arch = "wasm32")]
    job();
}

/// Once a frame: screenshots pasted into documents are read, and the
/// text of the pictures read goes where it was asked for.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // Ctrl+V with a picture on the clipboard, in a document that is not
    // a note rendered live (crate::live_images saves those)
    let pasted: Vec<(u64, Arc<ColorImage>)> = app
        .tabs
        .iter_mut()
        .filter_map(|t| Some((t.id, t.view.pasted_picture.take()?)))
        .collect();
    for (tab, image) in pasted {
        if crate::platform::IS_WEB {
            app.notify(ctx, "Text from pictures (OCR) is in the desktop app");
            continue;
        }
        let tab = match app.tabs.iter().position(|t| t.id == tab) {
            Some(i) => app.tabs[crate::views::document_index(app, i)].id,
            None => continue,
        };
        start(app, ctx, image, Target::Insert(tab));
    }
    if app.ocr.running == 0 {
        return;
    }
    let done: Vec<Done> = match app.ocr.inbox.lock() {
        Ok(mut inbox) => std::mem::take(&mut *inbox),
        Err(_) => return,
    };
    for (target, text) in done {
        app.ocr.running = app.ocr.running.saturating_sub(1);
        let text = match text {
            Ok(t) if t.is_empty() => {
                app.notify(ctx, "No text was found in the picture");
                continue;
            }
            Ok(t) => t,
            Err(e) => {
                app.notify(ctx, format!("The text could not be read: {e}"));
                continue;
            }
        };
        let lines = text.lines().count();
        let lines = if lines == 1 {
            "1 line".to_string()
        } else {
            format!("{lines} lines")
        };
        match target {
            Target::Clipboard => {
                ctx.copy_text(text);
                app.notify(ctx, format!("Copied the text of the picture ({lines})"));
            }
            Target::NewTab => {
                app.new_document();
                let last = app.tabs.len() - 1;
                app.tabs[last].doc.insert(&text);
                app.activate(last);
                app.notify(ctx, format!("The text of the picture ({lines})"));
            }
            Target::Insert(tab) => {
                let Some(i) = app.tabs.iter().position(|t| t.id == tab) else {
                    continue;
                };
                app.tabs[i].doc.insert(&text);
                app.notify(ctx, format!("Pasted the text of the picture ({lines})"));
            }
        }
    }
}

/// The folder the models are downloaded into.
#[cfg(not(target_arch = "wasm32"))]
fn models_dir() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("NOTEPADEX_OCR_MODELS") {
        return dir.into();
    }
    crate::app::config_dir().join("ocr")
}

#[cfg(not(target_arch = "wasm32"))]
fn models_present() -> bool {
    let dir = models_dir();
    MODELS.iter().all(|(name, _, _)| dir.join(name).is_file())
}

#[cfg(target_arch = "wasm32")]
fn models_present() -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
static ENGINE: Mutex<Option<Arc<ocrs::OcrEngine>>> = Mutex::new(None);

/// Lets go of the engine. It is made again for the next picture.
#[cfg(not(target_arch = "wasm32"))]
pub fn free() {
    // (one that is being made is wanted)
    if let Ok(mut engine) = ENGINE.try_lock() {
        *engine = None;
    }
}

/// The engine, made once (its models read, downloaded first if need be).
#[cfg(not(target_arch = "wasm32"))]
fn engine() -> Result<Arc<ocrs::OcrEngine>, String> {
    // one at a time: a second picture waits for the first download
    let mut slot = ENGINE.lock().map_err(|_| "the OCR engine failed")?;
    if let Some(e) = slot.as_ref() {
        return Ok(e.clone());
    }
    let dir = models_dir();
    let mut models = Vec::new();
    for (name, url, sha256) in MODELS {
        let path = dir.join(name);
        if !path.is_file() {
            download(url, sha256, &path)?;
        }
        let model = rten::Model::load_file(&path).map_err(|e| {
            // a broken download is fetched again next time
            let _ = std::fs::remove_file(&path);
            format!("{name}: {e}")
        })?;
        models.push(model);
    }
    let recognition = models.pop();
    let detection = models.pop();
    let engine = ocrs::OcrEngine::new(ocrs::OcrEngineParams {
        detection_model: detection,
        recognition_model: recognition,
        ..Default::default()
    })
    .map_err(|e| e.to_string())?;
    let engine = Arc::new(engine);
    *slot = Some(engine.clone());
    Ok(engine)
}

/// Downloads `url` to `path` (through a `.part` file, so a download cut
/// short is not taken for a model).
#[cfg(not(target_arch = "wasm32"))]
fn download(url: &str, sha256: &str, path: &std::path::Path) -> Result<(), String> {
    use std::io::Read as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(300))
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("the OCR models could not be downloaded: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(64 << 20)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("the OCR models could not be downloaded: {e}"))?;
    nex_lsp::pins::check("the OCR model", &bytes, sha256)?;
    let part = path.with_extension("part");
    std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&part, path).map_err(|e| e.to_string())
}

/// The text in `image`, a line of text to a line.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_text(image: &ColorImage) -> Result<String, String> {
    let [w, h] = image.resolution();
    if w == 0 || h == 0 {
        return Ok(String::new());
    }
    let engine = engine()?;
    let rgb = rgb_on_white(image);
    let source =
        ocrs::ImageSource::from_bytes(&rgb, (w as u32, h as u32)).map_err(|e| e.to_string())?;
    let input = engine.prepare_input(source).map_err(|e| e.to_string())?;
    engine.get_text(&input).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
pub fn read_text(_image: &ColorImage) -> Result<String, String> {
    Err("text from pictures (OCR) is in the desktop app".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    #[test]
    fn transparent_pixels_are_white() {
        let image = ColorImage::new(
            [3, 1],
            vec![
                Color32::TRANSPARENT,
                Color32::BLACK,
                Color32::from_rgba_unmultiplied(0, 0, 0, 128),
            ],
        );
        assert_eq!(
            rgb_on_white(&image),
            vec![255, 255, 255, 0, 0, 0, 127, 127, 127]
        );
    }

    #[test]
    fn tidies_the_text() {
        assert_eq!(tidy("\n\n  Hello  \nworld \n\n"), "  Hello\nworld");
        assert_eq!(tidy("a\n\nb"), "a\n\nb");
        assert_eq!(tidy(" \n \n"), "");
    }

    #[test]
    fn commands_are_ours() {
        assert!(handles(CMD_OCR_COPY) && handles(CMD_OCR_NEW_TAB) && handles(CMD_OCR_PASTE));
        assert!(!handles(crate::image_view::CMD_IMAGE_ACTUAL));
        assert_eq!(palette_entries().count(), 3);
    }

    /// Reads a rendered line of text with the real models: run with
    /// NOTEPADEX_OCR_MODELS set to a folder holding them and
    /// NOTEPADEX_OCR_PICTURE to a PNG of the text "NotepadEX reads text".
    #[test]
    #[ignore]
    fn reads_a_picture() {
        let path = std::env::var("NOTEPADEX_OCR_PICTURE").expect("NOTEPADEX_OCR_PICTURE");
        let bytes = std::fs::read(path).unwrap();
        let (image, _) = crate::image_view::decode(&bytes, "PNG").unwrap();
        let text = tidy(&read_text(&image).unwrap());
        assert_eq!(text, "NotepadEX reads text");
    }
}
