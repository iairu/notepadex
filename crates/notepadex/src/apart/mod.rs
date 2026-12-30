//! Pictures, PDFs, and Word, EPUB, HTML and Excel files are read in a process of their own that has no files
//! and no network (nex-cell). They come from anywhere, their formats are
//! intricate, and a file made to take over its reader should get nothing
//! but itself. A reader that crashes or never ends does not take NotepadEX
//! with it either.
//!
//! What is asked is an [`Ask`] with the bytes of the file, what comes back an
//! [`Answer`] with pixels. [`answer`] works it out, in either place: in the
//! process on the desktop ([`link`]), and right here in the web app, which
//! the browser shuts in, and in most tests.
//!
//! An answer is not trusted: who has taken over the reader writes it. The
//! sizes in it are checked against what came with them ([`Image::new`]), and
//! so are the places and addresses of a PDF (crate::pdf_view::reader).
//!
//! All pictures share a process, which goes when there is nothing to read.
//! Every open PDF has its own. An office file gets a new one each time it is
//! read or written ([`office`]).
//!
//! NotepadEX's own drawings are not read this way: diagrams that it lays out
//! itself, its icons, and those of installed extensions.

mod cut;
#[cfg(not(target_arch = "wasm32"))]
mod link;
pub mod office;
mod picture;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

pub use cut::Part;
#[cfg(all(test, not(target_arch = "wasm32")))]
pub use link::{refuse_for_tests, Apart};
#[cfg(not(target_arch = "wasm32"))]
pub use link::{refused, run_if_asked, without_protection};
#[cfg(not(target_arch = "wasm32"))]
pub use picture::may_load_fonts;
pub use picture::{How, Image, Scale};

use crate::pdf_view::reader as pdf;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Ask {
    /// The picture that comes with it.
    Picture(How),
    /// The size of the SVG picture that comes with it.
    SvgSize,
    /// The picture as PNG.
    Png,
    /// The file with only that part of the picture.
    Crop(Part),
    /// To keep the PDF that comes with it as `version`. `base`: what comes
    /// is only the end of it, after that version.
    Open {
        version: u32,
        base: Option<u32>,
        password: String,
    },
    Close(u32),
    Pdf {
        version: u32,
        ask: pdf::Ask,
    },
    Office(office::Ask),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Answer {
    Failed(String),
    /// The picture has text, and this process has no fonts.
    NeedsFonts,
    Picture(picture::Shape),
    Size(f32, f32),
    Png,
    Cropped,
    Opened(pdf::About),
    Closed,
    Pdf(pdf::Answer),
    Office(office::Answer),
}

type Reply = Result<(Answer, Vec<u8>), String>;

/// The PDFs that are open where the answers are made.
#[derive(Default)]
struct Shelf(Mutex<HashMap<u32, Arc<pdf::Opened>>>);

impl Shelf {
    fn get(&self, version: u32) -> Result<Arc<pdf::Opened>, String> {
        let shelf = self.0.lock().unwrap_or_else(|e| e.into_inner());
        shelf.get(&version).cloned().ok_or("it is not open".into())
    }

    fn put(&self, version: u32, pdf: Option<pdf::Opened>) {
        let mut shelf = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match pdf {
            Some(pdf) => shelf.insert(version, Arc::new(pdf)),
            None => shelf.remove(&version),
        };
    }
}

/// Reads what `ask` is about.
fn answer(shelf: &Shelf, ask: Ask, bytes: Vec<u8>) -> (Answer, Vec<u8>) {
    let work = || -> Reply {
        Ok(match ask {
            Ask::Picture(how) => {
                let (shape, pixels) = picture::read(&bytes, &how)?;
                (Answer::Picture(shape), pixels)
            }
            Ask::SvgSize => {
                let size = crate::md_images::parse_svg(&bytes)?.size();
                (Answer::Size(size.width(), size.height()), Vec::new())
            }
            Ask::Png => (Answer::Png, picture::to_png(&bytes)?),
            Ask::Crop(part) => (Answer::Cropped, cut::crop(&bytes, &part)?),
            Ask::Open {
                version,
                base,
                password,
            } => {
                let bytes = match base {
                    None => bytes,
                    Some(base) => [shelf.get(base)?.bytes(), &bytes].concat(),
                };
                let (pdf, about) = pdf::Opened::read(bytes, &password)?;
                shelf.put(version, Some(pdf));
                (Answer::Opened(about), Vec::new())
            }
            Ask::Close(version) => {
                shelf.put(version, None);
                (Answer::Closed, Vec::new())
            }
            Ask::Pdf { version, ask } => {
                let (answer, pixels) = shelf.get(version)?.answer(ask, bytes);
                (Answer::Pdf(answer), pixels)
            }
            Ask::Office(ask) => {
                let (answer, bytes) = office::answer(ask, bytes)?;
                (Answer::Office(answer), bytes)
            }
        })
    };
    // (the readers fail on some damaged files)
    let done = nex_core::panics::quietly(std::panic::AssertUnwindSafe(work));
    if picture::fonts_were_missed() {
        return (Answer::NeedsFonts, Vec::new());
    }
    match done {
        Some(Ok(done)) => done,
        Some(Err(e)) => (Answer::Failed(e), Vec::new()),
        None => (
            Answer::Failed(crate::native_lang::ui("it is damaged").into_owned()),
            Vec::new(),
        ),
    }
}

/// Asks about a picture.
fn about_picture(ask: Ask, bytes: &[u8]) -> Reply {
    #[cfg(not(target_arch = "wasm32"))]
    if link::apart() {
        return link::about_picture(ask, bytes).and_then(fine);
    }
    fine(answer(&Shelf::default(), ask, bytes.to_vec()))
}

fn fine(reply: (Answer, Vec<u8>)) -> Reply {
    match reply {
        (Answer::Failed(e), _) => Err(e),
        reply => Ok(reply),
    }
}

/// Another answer than the question has.
fn odd<T>() -> Result<T, String> {
    Err("its reader gave no answer to that".into())
}

/// The picture in the file `bytes`. Takes as long as reading it does, some
/// seconds at the most.
pub fn picture(bytes: &[u8], how: How) -> Result<Image, String> {
    match about_picture(Ask::Picture(how), bytes)? {
        (Answer::Picture(shape), pixels) => Image::new(shape, pixels),
        _ => odd(),
    }
}

/// The width and height an SVG picture has.
pub fn svg_size(bytes: &[u8]) -> Result<egui::Vec2, String> {
    match about_picture(Ask::SvgSize, bytes)? {
        (Answer::Size(w, h), _) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => {
            Ok(egui::vec2(w, h))
        }
        _ => odd(),
    }
}

/// The picture in the file `bytes` as a PNG file.
pub fn to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    match about_picture(Ask::Png, bytes)? {
        (Answer::Png, png) if png.starts_with(b"\x89PNG") => Ok(png),
        _ => odd(),
    }
}

/// The picture in the file `bytes` cropped to `part`, as a file of the same
/// format.
pub fn crop(bytes: &[u8], part: Part) -> Result<Vec<u8>, String> {
    match about_picture(Ask::Crop(part), bytes)? {
        (Answer::Cropped, new) if !new.is_empty() => Ok(new),
        _ => odd(),
    }
}

/// Where a PDF is read.
pub struct PdfReader {
    place: Place,
    /// That of the file, if it has one.
    pub password: String,
}

enum Place {
    Here(Shelf),
    #[cfg(not(target_arch = "wasm32"))]
    Apart(link::PdfLink),
}

impl PdfReader {
    pub fn new() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if link::apart() {
            return Self::apart();
        }
        Self {
            place: Place::Here(Shelf::default()),
            password: String::new(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn apart() -> Self {
        Self {
            place: Place::Apart(link::PdfLink::default()),
            password: String::new(),
        }
    }

    /// Opens `bytes` as `version`. `base`: a version that is open and is the
    /// beginning of it, and how long that is.
    pub fn open(
        &self,
        version: u32,
        bytes: &Arc<Vec<u8>>,
        base: Option<(u32, usize)>,
    ) -> Result<pdf::About, String> {
        let done = match &self.place {
            Place::Here(shelf) => {
                let ask = Ask::Open {
                    version,
                    base: None,
                    password: self.password.clone(),
                };
                answer(shelf, ask, bytes.to_vec())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Place::Apart(link) => link.open(version, bytes, base, &self.password)?,
        };
        let _ = base;
        match fine(done)? {
            (Answer::Opened(about), _) => about.checked(),
            _ => odd(),
        }
    }

    pub fn close(&self, version: u32) {
        match &self.place {
            Place::Here(shelf) => shelf.put(version, None),
            #[cfg(not(target_arch = "wasm32"))]
            Place::Apart(link) => link.close(version),
        }
    }

    /// Asks about `version`, which is `bytes`, should it have to be opened
    /// again. `with` goes along with the question.
    pub fn ask(
        &self,
        version: u32,
        bytes: &Arc<Vec<u8>>,
        ask: pdf::Ask,
        with: Vec<u8>,
        limit: Duration,
    ) -> Result<(pdf::Answer, Vec<u8>), String> {
        let ask = Ask::Pdf { version, ask };
        let done = match &self.place {
            Place::Here(shelf) => answer(shelf, ask, with),
            #[cfg(not(target_arch = "wasm32"))]
            Place::Apart(link) => link.ask(version, bytes, ask, with, limit, &self.password)?,
        };
        let _ = (bytes, limit);
        match fine(done)? {
            (Answer::Pdf(answer), pixels) => Ok((answer, pixels)),
            _ => odd(),
        }
    }
}

/// Whether the system refused to shut the process in: then nothing is read,
/// unless the user wants it without ([`without_protection`]).
#[cfg(target_arch = "wasm32")]
pub fn refused() -> bool {
    false
}

#[cfg(target_arch = "wasm32")]
pub fn without_protection() {}

/// What a button to read without the process does.
const WITHOUT: &str = "Reads pictures, PDFs and Office files inside NotepadEX itself until you \
                       close it. Do this only for files you trust.";

/// Where a picture or PDF would be, when it cannot be read for want of the
/// process: a button to read it all the same. True when it was pressed; what
/// failed has to be read again then.
pub fn offer(ui: &mut egui::Ui, area: egui::Rect) -> bool {
    if !refused() {
        return false;
    }
    let size = egui::vec2(220.0, 28.0);
    let at = egui::Rect::from_center_size(area.center() + egui::vec2(0.0, 36.0), size);
    let pressed = ui
        .put(at, egui::Button::new("Open Without Protection"))
        .on_hover_text(WITHOUT)
        .clicked();
    if pressed {
        without_protection();
        ui.ctx().forget_all_images();
    }
    pressed
}
