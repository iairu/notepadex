//! Drawing pages, where the file is read. The same fonts and pictures are on
//! page after page: who draws a page keeps them for the next one
//! ([`Painters`]). Only a part of a page can be drawn too, as sharp as it is
//! shown however large the page is then.

use super::MAX_SIDE;
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, BezPath, Rect};
use hayro::vello_cpu;
use hayro::RenderCache;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The colours pages are shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Paper {
    /// Those of the file, on white.
    #[default]
    Original,
    /// Warmer and less bright.
    Sepia,
    /// Light on dark. Pictures stay as they are.
    Dark,
}

impl Paper {
    /// The colour of white paper.
    pub fn colour(self) -> [u8; 3] {
        let mut c = [255; 4];
        self.recolour(&mut c);
        [c[0], c[1], c[2]]
    }

    fn recolour(self, pixels: &mut [u8]) {
        match self {
            Paper::Original => {}
            Paper::Sepia => {
                for p in pixels.chunks_exact_mut(4) {
                    // (white becomes 251, 240, 217)
                    p[1] = (u16::from(p[1]) * 241 / 256) as u8;
                    p[2] = (u16::from(p[2]) * 218 / 256) as u8;
                    p[0] = (u16::from(p[0]) * 252 / 256) as u8;
                }
            }
            Paper::Dark => {
                for p in pixels.chunks_exact_mut(4) {
                    let [r, g, b] = [p[0], p[1], p[2]].map(i32::from);
                    // light and dark change places, the hue stays
                    let sum = r.max(g).max(b) + r.min(g).min(b);
                    let part = |v: i32| {
                        let v = v + 255 - sum;
                        // not on black, and not in white
                        (30 + v * 204 / 255) as u8
                    };
                    [p[0], p[1], p[2]] = [part(r), part(g), part(b)];
                }
            }
        }
    }
}

/// What is to be drawn of a page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Wanted {
    pub page: usize,
    /// The size of the whole page in pixels.
    pub size: [u32; 2],
    /// Of that: from the left, from the top, width, height.
    pub part: [u32; 4],
    pub paper: Paper,
}

impl Wanted {
    pub fn whole(page: usize, size: [u32; 2]) -> Wanted {
        Wanted {
            page,
            size,
            part: [0, 0, size[0], size[1]],
            paper: Paper::Original,
        }
    }

    /// Whether so much can be drawn at once.
    pub fn sound(&self) -> bool {
        let [x, y, w, h] = self.part.map(u64::from);
        let side = 1..=MAX_SIDE as u64;
        side.contains(&w)
            && side.contains(&h)
            && x + w <= u64::from(self.size[0])
            && y + h <= u64::from(self.size[1])
    }
}

fn settings() -> InterpreterSettings {
    InterpreterSettings::default()
}

/// Finds where a page has pictures.
struct Pictures(Vec<Rect>);

impl<'a> Device<'a> for Pictures {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        if matches!(image, Image::Raster(_)) {
            let place = Rect::new(0.0, 0.0, 1.0, 1.0);
            self.0.push(props.transform.transform_rect_bbox(place));
        }
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Draws light text on dark paper, but leaves the pictures be.
fn darken(pdf: &Pdf, want: &Wanted, to: Affine, pixels: &mut [u8]) {
    let page = &pdf.pages()[want.page];
    let cache = InterpreterCache::new();
    let area = Rect::new(0.0, 0.0, f64::from(want.size[0]), f64::from(want.size[1]));
    let mut ctx = Context::new(to, area, &cache, page.xref(), settings());
    let mut found = Pictures(Vec::new());
    interpret_page(page, &mut ctx, &mut found);
    let [_, _, w, h] = want.part.map(|n| n as usize);
    let [x, y] = [want.part[0], want.part[1]].map(f64::from);
    // (the picture of a scanned page is its paper)
    let paper = |r: &Rect| r.intersect(area).area() > 0.6 * area.area();
    let mut spans: Vec<[usize; 4]> = Vec::new();
    for r in found.0.iter().filter(|r| !paper(r)).take(5000) {
        let at = |v: f64, most: usize| v.clamp(0.0, most as f64) as usize;
        let s = [
            at((r.x0 - x).round(), w),
            at((r.y0 - y).round(), h),
            at((r.x1 - x).round(), w),
            at((r.y1 - y).round(), h),
        ];
        if s[0] < s[2] && s[1] < s[3] {
            spans.push(s);
        }
    }
    for (row, line) in pixels.chunks_exact_mut(w * 4).enumerate() {
        let mut here: Vec<(usize, usize)> = spans
            .iter()
            .filter(|s| (s[1]..s[3]).contains(&row))
            .map(|s| (s[0], s[2]))
            .collect();
        here.sort_unstable();
        let mut from = 0;
        for (a, b) in here {
            if a > from {
                Paper::Dark.recolour(&mut line[from * 4..a * 4]);
            }
            from = from.max(b);
        }
        Paper::Dark.recolour(&mut line[from * 4..]);
    }
}

/// The pixels of what is wanted.
fn paint<'a>(pdf: &'a Pdf, cache: &RenderCache<'a>, want: &Wanted) -> Option<Vec<u8>> {
    let page = pdf.pages().get(want.page).filter(|_| want.sound())?;
    let (w, h) = page.render_dimensions();
    let [x, y, wide, high] = want.part;
    let scale = |pixels: u32, points: f32| f64::from(pixels) / f64::from(points.max(1e-3));
    let whole = Affine::scale_non_uniform(scale(want.size[0], w), scale(want.size[1], h))
        * page.initial_transform(true).to_kurbo();
    let to = Affine::translate((-f64::from(x), -f64::from(y))) * whole;
    let mut ctx = vello_cpu::RenderContext::new(wide as u16, high as u16);
    hayro::render_into(
        page,
        cache,
        &settings(),
        &hayro::RenderSettings::default(),
        &mut ctx,
        to,
    );
    ctx.flush();
    let mut pixmap = vello_cpu::Pixmap::new(wide as u16, high as u16);
    ctx.render_with(
        &mut pixmap,
        &mut vello_cpu::Resources::default(),
        vello_cpu::RasterizerSettings {
            target_init: vello_cpu::TargetInit::Clear(vello_cpu::color::palette::css::WHITE),
            ..Default::default()
        },
    );
    let mut pixels = pixmap.data_as_u8_slice().to_vec();
    match want.paper {
        Paper::Dark => darken(pdf, want, whole, &mut pixels),
        paper => paper.recolour(&mut pixels),
    }
    Some(pixels)
}

/// Draws without keeping anything.
fn once(pdf: &Pdf, want: &Wanted) -> Option<Vec<u8>> {
    nex_core::panics::quietly(|| paint(pdf, &RenderCache::new(), want)).flatten()
}

/// Threads that draw the pages of one file, each with the fonts and pictures
/// of those it drew. What they keep cannot go from thread to thread.
#[derive(Default)]
pub struct Painters {
    #[cfg(not(target_arch = "wasm32"))]
    idle: Arc<std::sync::Mutex<Vec<std::sync::mpsc::Sender<Job>>>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct Job {
    want: Wanted,
    done: std::sync::mpsc::Sender<Option<Vec<u8>>>,
    /// To give it another one.
    painter: std::sync::mpsc::Sender<Job>,
}

/// How many wait for the next page.
#[cfg(not(target_arch = "wasm32"))]
const IDLE: usize = 2;
/// How long they do.
#[cfg(not(target_arch = "wasm32"))]
const WAIT: std::time::Duration = std::time::Duration::from_secs(20);
/// What was kept is let go of after so many pages.
#[cfg(not(target_arch = "wasm32"))]
const KEPT: usize = 60;
/// Objects can lie deep in each other.
#[cfg(not(target_arch = "wasm32"))]
const STACK: usize = 32 << 20;

impl Painters {
    #[cfg(target_arch = "wasm32")]
    pub fn draw(&self, pdf: &Arc<Pdf>, want: Wanted) -> Option<Vec<u8>> {
        once(pdf, &want)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn draw(&self, pdf: &Arc<Pdf>, want: Wanted) -> Option<Vec<u8>> {
        let (done, picture) = std::sync::mpsc::channel();
        loop {
            let waiting = self.idle.lock().unwrap_or_else(|e| e.into_inner()).pop();
            let new = waiting.is_none();
            let painter = match waiting {
                Some(painter) => painter,
                None => {
                    let (painter, jobs) = std::sync::mpsc::channel();
                    let (file, idle) = (pdf.clone(), Arc::downgrade(&self.idle));
                    let thread = std::thread::Builder::new().stack_size(STACK);
                    let started = thread.spawn(move || paint_on(&file, &idle, &jobs));
                    if started.is_err() {
                        return once(pdf, &want);
                    }
                    painter
                }
            };
            let job = Job {
                want,
                done: done.clone(),
                painter: painter.clone(),
            };
            if painter.send(job).is_ok() {
                break;
            }
            if new {
                return once(pdf, &want);
            }
        }
        drop(done);
        // (one that had just gone does not answer)
        picture.recv().unwrap_or_else(|_| once(pdf, &want))
    }
}

/// Draws what it is asked for until there was nothing for a while.
#[cfg(not(target_arch = "wasm32"))]
fn paint_on(
    pdf: &Pdf,
    idle: &std::sync::Weak<std::sync::Mutex<Vec<std::sync::mpsc::Sender<Job>>>>,
    jobs: &std::sync::mpsc::Receiver<Job>,
) {
    let mut cache = RenderCache::new();
    let mut drawn = 0;
    while let Ok(job) = jobs.recv_timeout(WAIT) {
        let made = nex_core::panics::quietly(std::panic::AssertUnwindSafe(|| {
            paint(pdf, &cache, &job.want)
        }));
        drawn += 1;
        if made.is_none() || drawn >= KEPT {
            cache = RenderCache::new();
            drawn = 0;
        }
        // the next page may be asked for as soon as this one is there
        let mut stays = false;
        if let Some(idle) = idle.upgrade() {
            let mut idle = idle.lock().unwrap_or_else(|e| e.into_inner());
            stays = idle.len() < IDLE;
            if stays {
                idle.push(job.painter);
            }
        }
        let _ = job.done.send(made.flatten());
        if !stays {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_paper_keeps_the_hue() {
        let dark = |c: [u8; 3]| {
            let mut p = [c[0], c[1], c[2], 255];
            Paper::Dark.recolour(&mut p);
            [p[0], p[1], p[2]]
        };
        assert_eq!(dark([255; 3]), [30; 3]);
        assert_eq!(dark([0; 3]), [234; 3]);
        // dark blue becomes light blue
        let [r, g, b] = dark([0, 0, 120]);
        assert!(r == g && b > r && r > 120, "{r} {g} {b}");
        let [r, g, b] = dark([255, 200, 200]);
        assert!(g == b && r > g && r < 120, "{r} {g} {b}");
        assert_eq!(Paper::Dark.colour(), [30; 3]);
        assert_eq!(Paper::Original.colour(), [255; 3]);
    }

    #[test]
    fn only_what_fits_is_drawn() {
        let mut w = Wanted::whole(0, [100, 200]);
        assert!(w.sound());
        w.part = [50, 0, 51, 10];
        assert!(!w.sound());
        w.part = [u32::MAX, 0, 1, 10];
        assert!(!w.sound());
        assert!(!Wanted::whole(0, [MAX_SIDE as u32 + 1, 10]).sound());
    }
}
