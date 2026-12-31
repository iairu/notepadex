//! What Notepad++ plugins paint straight onto the text, with no window of
//! their own: they get the device context of the Scintilla window (`GetDC`)
//! when it was painted (`SCN_PAINTED`, or its `WM_PAINT`) and draw there.
//!
//! NotepadEX draws the text itself, so that window has nothing in it. The
//! plugin paints on one colour there, the background of the text but for one
//! bit ([`key`]), and whatever has another colour afterwards is what it
//! painted ([`tiles`]). This is drawn over the text ([`draw`]).
//!
//! [`super::ink_window`] is the part with the windows, where the plugin runs.
//! A plugin in a process of its own is told with a posted message that there
//! is something to paint on, and sends what it painted when it is done. A
//! frame waits some milliseconds for that at most. Until it is there the last
//! painting moves along with the text.

use super::wire::{Reader, Writer};
use crate::app::App;
use crate::editor::TextArea;
use egui::{Color32, Rect};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The side of a tile, in pixels.
pub const TILE: usize = 128;
/// How often a plugin that painted nothing is told to paint, at most.
const REST: Duration = Duration::from_millis(100);
/// No screen is larger.
const MAX_SIDE: i32 = 32_768;

/// The plugins inside NotepadEX paint on the same windows: all of them are
/// this one.
pub const INSIDE: u32 = 0;

/// The colour plugins paint on: the background `back` (0xBBGGRR), but not
/// quite. Letters and lines that are smoothed fit the text behind them, and
/// what is painted in the very colour of the background is seen.
pub fn key(back: u32) -> u32 {
    (back & 0xFF_FFFF) ^ 0x01_0000
}

/// A pixel of a bitmap (0xRRGGBB) from a colour of Windows (0xBBGGRR).
pub fn pixel(colour: u32) -> u32 {
    (colour & 0xFF) << 16 | colour & 0xFF00 | colour >> 16 & 0xFF
}

/// Whether the plugin with this file may paint on a window: it names one of
/// the functions for that (also when it only looks them up later), or it is
/// a .NET program.
pub fn may_paint(dll: &[u8]) -> bool {
    const NAMES: [&[u8]; 5] = [
        b"GetDC",
        b"GetWindowDC",
        b"BeginPaint",
        b"GdipCreateFromHWND",
        b"_CorDllMain",
    ];
    let finders = NAMES.map(memchr::memmem::Finder::new);
    finders.iter().any(|f| f.find(dll).is_some())
}

// ----- where the plugin runs ----------------------------------------------------

/// A view plugins may paint on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    /// x, y, width and height in the main window, in pixels.
    pub place: [i32; 4],
    /// The background of the text, 0xBBGGRR.
    pub back: u32,
}

/// Answers `ask::VIEWS`: the main and the second view, if they are shown.
pub fn write_views(views: &[Option<Canvas>; 2]) -> Writer {
    views.iter().fold(Writer::default(), |w, v| match v {
        None => w.number(0),
        Some(c) => (c.place.iter())
            .fold(w.number(1), |w, n| w.number(*n as isize))
            .number(c.back as isize),
    })
}

pub fn read_views(bytes: &[u8]) -> Option<[Option<Canvas>; 2]> {
    let mut r = Reader(bytes);
    let mut out = [None, None];
    for v in &mut out {
        if r.number()? != 0 {
            let mut place = [0; 4];
            for n in &mut place {
                *n = i32::try_from(r.number()?).ok()?;
            }
            let back = r.number()? as u32;
            *v = Some(Canvas { place, back });
        }
    }
    Some(out)
}

/// The tiles of a picture that a plugin painted on, as RGBA, each with its
/// column and row. `pixels` are 0xRRGGBB, `width` in a row; what still has
/// the colour `key` is see-through.
pub fn tiles(pixels: &[u32], width: usize, key: u32, mut out: impl FnMut([usize; 2], Vec<u8>)) {
    if width == 0 {
        return;
    }
    for (row, band) in pixels.chunks(width * TILE).enumerate() {
        for col in 0..width.div_ceil(TILE) {
            let (from, to) = (col * TILE, ((col + 1) * TILE).min(width));
            let lines = || band.chunks_exact(width).map(|l| &l[from..to]);
            let blank = lines().all(|l| l.iter().fold(0, |d, p| d | (p ^ key)) & 0xFF_FFFF == 0);
            if blank {
                continue;
            }
            let mut rgba = Vec::with_capacity((to - from) * TILE * 4);
            for p in lines().flatten() {
                rgba.extend_from_slice(&match (p ^ key) & 0xFF_FFFF {
                    0 => [0; 4],
                    _ => [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 0xFF],
                });
            }
            out([col, row], rgba);
        }
    }
}

/// What of a view was sent to NotepadEX.
#[derive(Default)]
pub struct Sent {
    size: [usize; 2],
    /// The tiles by column and row, with a number made of their pixels.
    tiles: HashMap<[usize; 2], u64>,
}

impl Sent {
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Writes what is new in a view: `pixels` is the picture of `size` the
    /// plugin painted on `key`; None when there is none. Whether anything is.
    pub fn write(
        &mut self,
        w: Writer,
        size: [usize; 2],
        picture: Option<(&[u32], u32)>,
    ) -> (Writer, bool) {
        use std::hash::Hasher as _;
        let anew = size != self.size;
        let old = std::mem::take(&mut self.tiles);
        let mut changed = Vec::new();
        if let Some((pixels, key)) = picture {
            tiles(pixels, size[0], key, |at, rgba| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                h.write(&rgba);
                let number = h.finish();
                if anew || old.get(&at) != Some(&number) {
                    changed.push((at, rgba));
                }
                self.tiles.insert(at, number);
            });
        }
        let gone = old.keys().filter(|at| !self.tiles.contains_key(*at));
        changed.extend(gone.map(|at| (*at, Vec::new())));
        self.size = size;
        let news = anew || !changed.is_empty();
        let mut w = w
            .number(anew as isize)
            .number(size[0] as isize)
            .number(size[1] as isize)
            .number(changed.len() as isize);
        for ([col, row], rgba) in &changed {
            w = w.number(*col as isize).number(*row as isize).bytes(rgba);
        }
        (w, news)
    }
}

// ----- NotepadEX -----------------------------------------------------------------

/// What a view looks like, as far as a plugin's painting depends on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    canvas: Canvas,
    tab: u64,
    /// The text, its folds, and the selection.
    revision: (u64, u64),
    sel: (usize, usize),
    area: TextArea,
}

/// What one plugin painted on a view.
#[derive(Default)]
struct Sheet {
    size: [usize; 2],
    tiles: HashMap<[usize; 2], (egui::TextureHandle, [usize; 2])>,
    /// The view it was painted for.
    of: Option<Look>,
}

/// A plugin, by the number of its process ([`INSIDE`]: in this one).
#[derive(Default)]
struct Painter {
    /// It was told to paint and is not done.
    busy: bool,
    /// When that was.
    told: Option<Instant>,
    /// The views as it saw them last, and when.
    saw: Option<[Option<Look>; 2]>,
    at: Option<Instant>,
    /// It is told again then, though nothing changed.
    again: Option<Instant>,
    /// The graphics card forgot the sheets: it is shown no view once, so
    /// that it sends all of them again and not only what changed.
    lost: bool,
    sheets: [Sheet; 2],
}

impl Painter {
    fn paints(&self) -> bool {
        self.sheets.iter().any(|s| !s.tiles.is_empty())
    }
}

/// What the plugins painted on the two views.
#[derive(Default)]
pub struct Ink {
    looks: [Option<Look>; 2],
    painters: HashMap<u32, Painter>,
    seen: crate::textures::Seen,
}

impl Ink {
    /// Whether plugin `who` is to paint, and how soon. At once: it counts
    /// as told.
    pub fn due(&mut self, who: u32) -> Option<Duration> {
        if self.seen.lost() {
            for p in self.painters.values_mut() {
                p.lost |= p.paints() || p.busy;
            }
        }
        let p = self.painters.entry(who).or_default();
        if p.busy {
            return None;
        }
        if p.saw == Some(self.looks) && !p.lost {
            let left = p.again?.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Some(left);
            }
        }
        // most plugins paint nothing: they need not hear of every step while
        // the text is scrolled
        let wait = match p.at.filter(|_| !p.paints()) {
            Some(at) => REST.saturating_sub(at.elapsed()),
            None => Duration::ZERO,
        };
        p.busy = wait.is_zero();
        p.told = p.busy.then(Instant::now);
        Some(wait)
    }

    /// The plugins that paint now, but for those that take their time.
    pub fn awaited(&self) -> Vec<u32> {
        let all = self.painters.keys().copied();
        all.filter(|who| self.is_painting(*who)).collect()
    }

    /// Whether plugin `who` is painting: what it asks for meanwhile is no
    /// reason to draw a frame, which would keep it waiting for the next
    /// answer. There is one when it is done.
    pub fn is_painting(&self, who: u32) -> bool {
        const LONG: Duration = Duration::from_secs(1);
        let p = self.painters.get(&who);
        p.is_some_and(|p| p.busy && p.told.is_some_and(|at| at.elapsed() < LONG))
    }

    /// The views for plugin `who` to paint on.
    pub fn views(&mut self, who: u32) -> [Option<Canvas>; 2] {
        let p = self.painters.entry(who).or_default();
        let looks = match std::mem::take(&mut p.lost) {
            true => [None; 2],
            false => self.looks,
        };
        p.saw = Some(looks);
        // (none seen: it is told of the views right after)
        p.at = (looks == self.looks).then(Instant::now);
        p.again = None;
        looks.map(|l| l.map(|l| l.canvas))
    }

    /// Plugin `who` has painted: takes what it sent. None when that is not
    /// as it should be; then none of the rest of it is taken.
    pub fn take(&mut self, ctx: &egui::Context, who: u32, r: &mut Reader) -> Option<()> {
        let p = self.painters.get_mut(&who)?;
        p.busy = false;
        for (sheet, look) in p.sheets.iter_mut().zip(p.saw?) {
            let anew = r.number()? != 0;
            let mut side = || usize::try_from(r.number()?).ok();
            let size = [side()?, side()?];
            let place = look.map_or([0; 4], |l| l.canvas.place);
            if size != [place[2], place[3]].map(|n| n.max(0) as usize) {
                return None;
            }
            if anew || size != sheet.size {
                sheet.tiles.clear();
            }
            (sheet.size, sheet.of) = (size, look);
            for _ in 0..r.number()? {
                let mut side = || usize::try_from(r.number()?).ok();
                let at = [side()?, side()?];
                let rgba = r.bytes()?;
                if rgba.is_empty() {
                    sheet.tiles.remove(&at);
                    continue;
                }
                let part = |n: usize| {
                    let from = at[n].checked_mul(TILE)?;
                    size[n].checked_sub(from).filter(|s| *s > 0)
                };
                let tile = [part(0)?.min(TILE), part(1)?.min(TILE)];
                if rgba.len() != tile[0] * tile[1] * 4 {
                    return None;
                }
                let image = egui::ColorImage::from_rgba_unmultiplied(tile, rgba);
                let options = egui::TextureOptions::NEAREST;
                match sheet.tiles.get_mut(&at) {
                    Some((texture, _)) => texture.set(image, options),
                    None => {
                        let texture = ctx.load_texture("plugin ink", image, options);
                        sheet.tiles.insert(at, (texture, tile));
                    }
                }
            }
        }
        Some(())
    }

    /// The process of a plugin ended: its paintings go with it.
    pub fn forget(&mut self, who: u32) {
        self.painters.remove(&who);
    }

    /// The same after `wait`.
    pub fn again_after(&mut self, who: u32, wait: Duration) {
        if let Some(p) = self.painters.get_mut(&who) {
            p.again = Some(Instant::now() + wait);
        }
    }

    /// The plugin does something now that may change what it paints.
    pub fn again(&mut self, who: u32) {
        if let Some(p) = self.painters.get_mut(&who) {
            p.saw = None;
        }
    }
}

/// Looks at the views, before the plugins are told to paint. `places`: where
/// they are in the window, in pixels, unless a plugin shows something else.
pub fn look(app: &mut App, places: [Option<[i32; 4]>; 2]) {
    let mut looks = [None, None];
    for (view, place) in places.into_iter().enumerate() {
        let shown = crate::views::shown(app, view == 1);
        let (Some(i), Some(place)) = (shown, place) else {
            continue;
        };
        let tab = &app.tabs[i];
        let Some(area) = tab.view.text_area else {
            continue;
        };
        let fits = |n: i32| (1..=MAX_SIDE).contains(&n);
        if !fits(place[2]) || !fits(place[3]) {
            continue;
        }
        let doc = &tab.doc;
        looks[view] = Some(Look {
            canvas: Canvas {
                place,
                back: super::colorref(app.theme.editor.bg),
            },
            tab: tab.id,
            revision: (doc.revision(), doc.fold_revision()),
            sel: (doc.sel.anchor, doc.sel.caret),
            area,
        });
    }
    app.npp.ink.looks = looks;
}

/// Draws what the plugins painted over the text, below menus and dialogs.
pub fn draw(app: &App, ctx: &egui::Context) {
    let k = ctx.pixels_per_point();
    let ink = &app.npp.ink;
    for painter in ink.painters.values() {
        for (view, sheet) in painter.sheets.iter().enumerate() {
            let (Some(of), false) = (sheet.of, sheet.tiles.is_empty()) else {
                continue;
            };
            let Some(tab) = crate::views::shown(app, view == 1).map(|i| &app.tabs[i]) else {
                continue;
            };
            let (Some(area), Some(clip)) = (tab.view.text_area, tab.view.screen_rect) else {
                continue;
            };
            // of another document, or on other rows
            if ink.looks[view].is_none() || of.tab != tab.id || of.area.cell != area.cell {
                continue;
            }
            // the text was scrolled since
            let moved = (area.origin - of.area.origin) * k;
            let corner = egui::vec2(
                (clip.min.x * k).trunc() + moved.x.round(),
                (clip.min.y * k).trunc() + moved.y.round(),
            );
            let painter = ctx
                .layer_painter(egui::LayerId::background())
                .with_clip_rect(clip);
            for ([col, row], (texture, size)) in &sheet.tiles {
                let at = corner + egui::vec2((col * TILE) as f32, (row * TILE) as f32);
                let size = egui::vec2(size[0] as f32, size[1] as f32);
                let rect = Rect::from_min_size((at / k).to_pos2(), size / k);
                let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                painter.image(texture.id(), rect, uv, Color32::WHITE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACK: u32 = 0xFF_FFFF;

    fn canvas(w: i32, h: i32) -> Canvas {
        Canvas {
            place: [10, 20, w, h],
            back: BACK,
        }
    }

    fn look(w: i32, h: i32, revision: u64) -> Look {
        Look {
            canvas: canvas(w, h),
            tab: 1,
            revision: (revision, 0),
            sel: (0, 0),
            area: TextArea {
                origin: egui::pos2(40.0, 0.0),
                cell: egui::vec2(8.0, 16.0),
                margins: [0.0; 4],
                mirror: None,
                tab: 4,
                advances: None,
            },
        }
    }

    #[test]
    fn what_is_painted_is_told_from_the_background() {
        let k = pixel(key(BACK));
        assert_eq!(k, 0xFF_FFFE);
        // 200 x 130: two columns and two rows of tiles
        let mut p = vec![k; 200 * 130];
        // the very colour of the background, in the first row and the last
        // tile; Windows leaves anything in the fourth byte
        p[0] = 0xAA00_0000 | 0xFF_FFFF;
        p[200 * 129 + 199] = 0x12_3456;
        p[5] = 0x7700_0000 | k;
        let mut found = Vec::new();
        tiles(&p, 200, k, |at, rgba| found.push((at, rgba)));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].0, [0, 0]);
        assert_eq!(found[0].1.len(), TILE * TILE * 4);
        assert_eq!(found[0].1[..8], [255, 255, 255, 255, 0, 0, 0, 0]);
        assert!(found[0].1[8..].iter().all(|b| *b == 0));
        assert_eq!(found[1].0, [1, 1]);
        assert_eq!(found[1].1.len(), 72 * 2 * 4);
        assert_eq!(found[1].1[72 * 2 * 4 - 4..], [0x12, 0x34, 0x56, 255]);
        tiles(&[], 0, k, |_, _| panic!("no window"));
    }

    #[test]
    fn the_views_arrive_at_the_plugin() {
        let views = [None, Some(canvas(300, 200))];
        assert_eq!(read_views(&write_views(&views).0), Some(views));
        assert_eq!(read_views(&[1, 2, 3]), None);
    }

    #[test]
    fn plugins_that_may_paint() {
        assert!(may_paint(b"..USER32.dll\0..GetDCEx\0"));
        assert!(may_paint(b"mscoree.dll\0_CorDllMain\0"));
        assert!(!may_paint(b"USER32.dll\0SendMessageW\0"));
    }

    fn sizes(ink: &Ink) -> usize {
        ink.painters[&7].sheets[0].tiles.len()
    }

    #[test]
    #[cfg_attr(miri, ignore = "it paints longer there than a plugin that rests")]
    fn paintings_are_taken_and_changed() {
        let ctx = egui::Context::default();
        let mut ink = Ink::default();
        assert!(ink.due(7).unwrap().is_zero(), "it hears of the first view");
        assert_eq!(ink.due(7), None, "it is painting");
        ink.looks[0] = Some(look(200, 130, 1));
        let views = ink.views(7);
        let size = [200, 130];
        let k = pixel(key(views[0].unwrap().back));
        let mut p = vec![k; 200 * 130];
        p[0] = 0;
        let mut sent: [Sent; 2] = Default::default();
        let mut send = |ink: &mut Ink, p: &[u32]| {
            let (w, news) = sent[0].write(Writer::default(), size, Some((p, k)));
            let (w, _) = sent[1].write(w, [0; 2], None);
            (ink.take(&ctx, 7, &mut Reader(&w.0)), news)
        };
        assert_eq!(send(&mut ink, &p), (Some(()), true));
        assert_eq!(sizes(&ink), 1);
        assert_eq!(send(&mut ink, &p), (Some(()), false), "the same again");
        assert_eq!(ink.due(7), None, "nothing changed");
        // it moves to another tile
        ink.looks[0] = Some(look(200, 130, 2));
        assert!(ink.due(7).unwrap().is_zero(), "at once: it paints");
        ink.views(7);
        p[0] = k;
        p[150] = 0;
        assert_eq!(send(&mut ink, &p), (Some(()), true));
        assert_eq!(sizes(&ink), 1);
        assert!(ink.painters[&7].sheets[0].tiles.contains_key(&[1, 0]));
        // and is gone: now it hears of changes now and then
        p[150] = k;
        assert_eq!(send(&mut ink, &p), (Some(()), true));
        assert_eq!(sizes(&ink), 0);
        ink.looks[0] = Some(look(200, 130, 3));
        let wait = ink.due(7).unwrap();
        assert!(!wait.is_zero() && wait <= REST);
        ink.forget(7);
        assert!(ink.painters.is_empty());
    }

    /// A plugin sends only what changed, but after a driver reset all of it.
    #[test]
    fn paintings_come_back_after_a_reset() {
        let ctx = egui::Context::default();
        let mut ink = Ink::default();
        ink.looks[0] = Some(look(200, 130, 1));
        let mut sent: [Sent; 2] = Default::default();
        let mut round = |ink: &mut Ink| {
            assert!(ink.due(7).unwrap().is_zero());
            let views = ink.views(7);
            let mut w = Writer::default();
            for (sent, view) in sent.iter_mut().zip(views) {
                let size = view.map_or([0; 2], |v| [v.place[2] as usize, v.place[3] as usize]);
                let k = pixel(view.map_or(0, |v| key(v.back)));
                let mut p = vec![k; size[0] * size[1]];
                p.iter_mut().take(1).for_each(|p| *p = 0);
                w = sent.write(w, size, view.map(|_| (&*p, k))).0;
            }
            assert!(ink.take(&ctx, 7, &mut Reader(&w.0)).is_some());
        };
        let texture = |ink: &Ink| ink.painters[&7].sheets[0].tiles[&[0, 0]].0.id();
        round(&mut ink);
        let before = texture(&ink);
        assert_eq!(ink.due(7), None);

        crate::textures::again(&ctx);
        round(&mut ink);
        assert_eq!(sizes(&ink), 0, "the empty ones are gone");
        round(&mut ink);
        assert_eq!(sizes(&ink), 1);
        assert_ne!(texture(&ink), before);
        assert_eq!(ink.due(7), None, "and that was it");
    }

    /// A plugin in a process of its own may send anything.
    #[test]
    fn nonsense_is_not_taken() {
        let ctx = egui::Context::default();
        let mut ink = Ink::default();
        ink.looks[0] = Some(look(200, 130, 1));
        let mut take = |n: &[isize], rgba: usize| {
            ink.due(7);
            ink.views(7);
            let w = n.iter().fold(Writer::default(), |w, n| w.number(*n));
            let w = w.bytes(&vec![9; rgba]);
            let w = (0..4).fold(w, |w, _| w.number(0));
            let r = ink.take(&ctx, 7, &mut Reader(&w.0));
            (r.is_some(), sizes(&ink))
        };
        let full = TILE * TILE * 4;
        assert_eq!(take(&[1, 201, 130, 1, 0, 0], full), (false, 0), "size");
        assert_eq!(take(&[1, -1, 130, 1, 0, 0], full), (false, 0));
        assert_eq!(take(&[1, 200, 130, 1, 2, 0], full), (false, 0), "outside");
        assert_eq!(take(&[1, 200, 130, 1, isize::MAX, 0], full), (false, 0));
        assert_eq!(take(&[1, 200, 130, 1, -1, 0], full), (false, 0));
        assert_eq!(take(&[1, 200, 130, 1, 0, 0], full - 4), (false, 0), "bytes");
        assert_eq!(take(&[1, 200, 130, isize::MAX, 0, 0], full), (false, 0));
        assert_eq!(take(&[1, 200, 130, 1, 0, 0], full), (true, 1));
        assert_eq!(take(&[1, 200], 0), (false, 1), "cut off");
    }
}
