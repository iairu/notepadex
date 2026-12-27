//! Pictures in squares.

use crate::{Frame, MAX_PIXELS, MAX_SIDE, MAX_TILE, TILE};
use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::{ExtendedColorType, ImageDecoder};
use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use std::collections::VecDeque;
use std::time::Duration;
use web_time::Instant;

/// How a square is written: its first byte.
const PACKED: u8 = 1;
const JPEG: u8 = 2;
/// The quality of JPEG while something moves, and when it stands still.
const ROUGH: u8 = 55;
const FINE: u8 = 88;
/// It stands still when it did not change for so long.
const STILL: Duration = Duration::from_millis(700);

/// The size in which a screen is sent: its own, or a smaller one.
pub fn fit(width: usize, height: usize) -> (usize, usize) {
    let (w, h) = (width.max(1) as f64, height.max(1) as f64);
    let side = MAX_SIDE as f64 / w.max(h);
    let area = (MAX_PIXELS as f64 / (w * h)).sqrt();
    let by = side.min(area).min(1.0);
    let scale = |n: f64| ((n * by) as usize).max(1);
    (scale(w), scale(h))
}

/// The picture in another, smaller size.
pub fn shrink(f: &Frame, width: usize, height: usize) -> Frame {
    if (f.width, f.height) == (width, height) {
        return f.clone();
    }
    let mut pixels = Vec::with_capacity(width * height * 4);
    // each pixel is the mean of those it covers
    let span = |i: usize, n: usize, of: usize| {
        let a = i * of / n;
        a..((i + 1) * of).div_ceil(n).clamp(a + 1, of)
    };
    let columns: Vec<_> = (0..width).map(|x| span(x, width, f.width)).collect();
    for y in 0..height {
        let rows = span(y, height, f.height);
        for c in &columns {
            let mut sum = [0u32; 3];
            for row in rows.clone() {
                let line = &f.pixels[(row * f.width + c.start) * 4..(row * f.width + c.end) * 4];
                for p in line.as_chunks::<4>().0 {
                    for (s, b) in sum.iter_mut().zip(p) {
                        *s += u32::from(*b);
                    }
                }
            }
            let n = (rows.len() * c.len()) as u32;
            pixels.extend(sum.map(|s| (s / n) as u8));
            pixels.push(255);
        }
    }
    Frame {
        width,
        height,
        pixels,
    }
}

/// Where square `at` is in a picture of this size: x, y, width and height.
/// None when there is no such square.
pub fn place(at: usize, width: usize, height: usize) -> Option<(usize, usize, usize, usize)> {
    let columns = width.div_ceil(TILE).max(1);
    let (x, y) = (at % columns * TILE, at / columns * TILE);
    (y < height && x < width).then(|| (x, y, TILE.min(width - x), TILE.min(height - y)))
}

#[derive(Clone, Copy, Default)]
struct State {
    /// Waits to be sent.
    waits: bool,
    /// Changed the last time.
    changed: Option<Instant>,
    /// Was sent roughly.
    rough: bool,
}

/// Finds what changed from picture to picture, and writes it.
pub struct Cutter {
    /// The screen as it is now.
    now: Frame,
    state: Vec<State>,
    /// The squares to send; the one that waits longest comes first.
    queue: VecDeque<usize>,
}

impl Cutter {
    /// For pictures of the size of this one, which is all new.
    pub fn new(first: Frame) -> Cutter {
        let n = first.width.div_ceil(TILE) * first.height.div_ceil(TILE);
        let mut c = Cutter {
            now: first,
            state: vec![State::default(); n],
            queue: VecDeque::new(),
        };
        c.again();
        c
    }

    pub fn size(&self) -> (usize, usize) {
        (self.now.width, self.now.height)
    }

    /// Everything has to be sent (again).
    pub fn again(&mut self) {
        for s in &mut self.state {
            s.waits = true;
        }
        self.queue = (0..self.state.len()).collect();
    }

    /// Takes the next picture, of the same size. Returns whether anything
    /// changed.
    pub fn look(&mut self, next: Frame) -> bool {
        debug_assert_eq!(self.size(), (next.width, next.height));
        if next.pixels.len() != self.now.pixels.len() {
            return false;
        }
        let time = Instant::now();
        let mut any = false;
        for at in 0..self.state.len() {
            let Some((x, y, w, h)) = place(at, next.width, next.height) else {
                continue;
            };
            let same = (y..y + h).all(|y| {
                let line = (y * next.width + x) * 4..(y * next.width + x + w) * 4;
                self.now.pixels[line.clone()] == next.pixels[line]
            });
            if same {
                continue;
            }
            any = true;
            self.state[at].changed = Some(time);
            self.wait(at);
        }
        self.now = next;
        any
    }

    fn wait(&mut self, at: usize) {
        if !std::mem::replace(&mut self.state[at].waits, true) {
            self.queue.push_back(at);
        }
    }

    /// Whether there is something to send now or soon.
    pub fn is_busy(&self) -> bool {
        !self.queue.is_empty() || self.state.iter().any(|s| s.rough)
    }

    /// The next squares to send, with their numbers: some more than `most`
    /// bytes at the most, and none when nothing changed.
    pub fn next(&mut self, most: usize) -> Vec<(u16, Vec<u8>)> {
        let still = |s: &State| s.changed.is_none_or(|t| t.elapsed() > STILL);
        if self.queue.is_empty() {
            // time for those that were sent roughly
            for at in 0..self.state.len() {
                if self.state[at].rough && still(&self.state[at]) {
                    self.wait(at);
                }
            }
        }
        let (mut out, mut size) = (Vec::new(), 0);
        while size < most {
            let Some(at) = self.queue.pop_front() else {
                break;
            };
            let s = &mut self.state[at];
            s.waits = false;
            let fine = s.rough && still(s);
            let (data, exact) = self.write(at, fine);
            self.state[at].rough = !exact && !fine;
            size += data.len();
            out.push((at as u16, data));
        }
        out
    }

    /// Writes a square; also whether it is exact.
    fn write(&self, at: usize, fine: bool) -> (Vec<u8>, bool) {
        let Some((x, y, w, h)) = place(at, self.now.width, self.now.height) else {
            return (Vec::new(), true);
        };
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in y..y + h {
            let line = &self.now.pixels[(y * self.now.width + x) * 4..][..w * 4];
            line.as_chunks::<4>()
                .0
                .iter()
                .for_each(|p| rgb.extend_from_slice(&p[..3]));
        }
        if let Some(packed) = pack(&rgb) {
            return (packed, true);
        }
        let mut quality = if fine { FINE } else { ROUGH };
        loop {
            let mut out = vec![JPEG];
            let done = JpegEncoder::new_with_quality(&mut out, quality).encode(
                &rgb,
                w as u32,
                h as u32,
                ExtendedColorType::Rgb8,
            );
            if done.is_ok() && out.len() <= MAX_TILE || quality < 20 {
                return (out, false);
            }
            quality -= 15;
        }
    }
}

/// A square with at most 256 colours: the colours, and which one each pixel
/// has. None when there are more.
fn pack(rgb: &[u8]) -> Option<Vec<u8>> {
    const SLOTS: usize = 1024;
    const FREE: u16 = u16::MAX;
    let mut slots = [(0u32, FREE); SLOTS];
    let mut colours: Vec<[u8; 3]> = Vec::with_capacity(256);
    let mut which = Vec::with_capacity(rgb.len() / 3);
    let mut last = None;
    for &p in rgb.as_chunks::<3>().0 {
        if let Some((colour, n)) = last {
            if colour == p {
                which.push(n);
                continue;
            }
        }
        let key = u32::from_le_bytes([p[0], p[1], p[2], 0]);
        let mut slot = (key.wrapping_mul(0x9E37_79B1) >> 22) as usize;
        let n = loop {
            match slots[slot] {
                (_, FREE) => {
                    if colours.len() == 256 {
                        return None;
                    }
                    slots[slot] = (key, colours.len() as u16);
                    colours.push(p);
                    break (colours.len() - 1) as u8;
                }
                (k, n) if k == key => break n as u8,
                _ => slot = (slot + 1) % SLOTS,
            }
        };
        last = Some((p, n));
        which.push(n);
    }
    let mut out = vec![PACKED, (colours.len().max(1) - 1) as u8];
    out.extend(colours.concat());
    // (one colour needs nothing else)
    if colours.len() > 1 {
        out.extend(compress_to_vec(&which, 4));
    }
    Some(out)
}

/// The pixels of a square that arrived: red, green, blue and 255 for each.
/// None when it is no square of this size. It comes from somebody else, so
/// nothing in it is trusted.
pub fn open(data: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let (kind, data) = data.split_first()?;
    let n = width * height;
    if n == 0 || width > TILE || height > TILE || data.len() > MAX_TILE {
        return None;
    }
    let mut out = Vec::with_capacity(n * 4);
    match *kind {
        PACKED => {
            let (count, data) = data.split_first()?;
            let count = usize::from(*count) + 1;
            let (colours, which) = data.split_at_checked(count * 3)?;
            let colours = colours.as_chunks::<3>().0;
            let mut push = |c: &[u8; 3]| out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            if count == 1 {
                (0..n).for_each(|_| push(&colours[0]));
            } else {
                let which = decompress_to_vec_with_limit(which, n).ok()?;
                if which.len() != n {
                    return None;
                }
                for w in which {
                    push(colours.get(usize::from(w))?);
                }
            }
        }
        JPEG => {
            // the size is looked at before anything is unpacked
            let d = JpegDecoder::new(std::io::Cursor::new(data)).ok()?;
            if d.dimensions() != (width as u32, height as u32)
                || d.color_type() != image::ColorType::Rgb8
            {
                return None;
            }
            let mut rgb = vec![0; n * 3];
            d.read_image(&mut rgb).ok()?;
            for p in rgb.as_chunks::<3>().0 {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something like a page of text beside a photo.
    fn page(width: usize, height: usize, shift: usize) -> Frame {
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let p = if x < width / 2 {
                    let ink = y % 16 < 10 && ((x + shift) * 7 + y / 16 * 13) % 11 < 4;
                    [if ink { 40 } else { 250 }; 3]
                } else {
                    [(x * y / 64) as u8, (x + y) as u8, (x * 3) as u8]
                };
                pixels.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        Frame {
            width,
            height,
            pixels,
        }
    }

    fn put(screen: &mut Frame, all: Vec<(u16, Vec<u8>)>) {
        for (at, data) in all {
            assert!(data.len() <= MAX_TILE);
            let (x, y, w, h) = place(at.into(), screen.width, screen.height).unwrap();
            let square = open(&data, w, h).unwrap();
            for row in 0..h {
                let to = ((y + row) * screen.width + x) * 4;
                screen.pixels[to..to + w * 4].copy_from_slice(&square[row * w * 4..][..w * 4]);
            }
        }
    }

    fn worst(a: &Frame, b: &Frame, columns: std::ops::Range<usize>) -> u8 {
        let mut worst = 0;
        for y in 0..a.height {
            for x in columns.clone() {
                let i = (y * a.width + x) * 4;
                for k in i..i + 3 {
                    worst = worst.max(a.pixels[k].abs_diff(b.pixels[k]));
                }
            }
        }
        worst
    }

    #[test]
    fn a_screen_arrives() {
        let first = page(700, 300, 0);
        let mut c = Cutter::new(first.clone());
        let mut there = Frame {
            pixels: vec![0; first.pixels.len()],
            ..first.clone()
        };
        let all = c.next(usize::MAX);
        assert_eq!(all.len(), 6 * 3);
        put(&mut there, all);
        // the text is exact (the squares wholly in it)
        assert_eq!(worst(&first, &there, 0..256), 0);
        // the photo once more, well
        put(&mut there, c.next(usize::MAX));
        assert!(!c.is_busy());

        // one key typed: one square
        let mut next = first.clone();
        next.pixels[(140 * 700 + 130) * 4] ^= 0xff;
        assert!(c.look(next.clone()));
        let all = c.next(usize::MAX);
        assert_eq!(all.iter().map(|t| t.0).collect::<Vec<_>>(), [7]);
        put(&mut there, all);
        assert_eq!(worst(&next, &there, 0..256), 0);
        assert!(!c.look(next));
    }

    #[test]
    fn what_stands_still_gets_better() {
        let first = page(256, 128, 0);
        let mut c = Cutter::new(first);
        let rough = c.next(usize::MAX);
        let photo = rough.iter().find(|t| t.1[0] == JPEG).unwrap().clone();
        let fine = c.next(usize::MAX);
        assert_eq!(fine[0].0, photo.0);
        assert!(fine[0].1.len() > photo.1.len());
        assert!(!c.is_busy() && c.next(usize::MAX).is_empty());
    }

    #[test]
    fn little_goes_at_once() {
        let mut c = Cutter::new(page(1280, 1024, 0));
        let some = c.next(1);
        assert_eq!(some.len(), 1);
        assert_eq!(c.next(usize::MAX).len(), 79);
    }

    #[test]
    fn large_screens_are_made_smaller() {
        assert_eq!(fit(1920, 1080), (1920, 1080));
        for (w, h) in [
            (3840, 2160),
            (7680, 1000),
            (1, 50_000),
            (5120, 2880),
            (0, 0),
        ] {
            let (a, b) = fit(w, h);
            assert!(a * b <= MAX_PIXELS && a <= MAX_SIDE && b <= MAX_SIDE && a * b > 0);
        }
        let grey = Frame {
            width: 5,
            height: 3,
            pixels: [90, 90, 90, 255].repeat(15),
        };
        let small = shrink(&grey, 2, 2);
        assert_eq!(small.pixels, [90, 90, 90, 255].repeat(4));
    }

    #[test]
    fn nonsense_is_no_panic() {
        let mut seed = 7u32;
        let mut byte = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        let good = Cutter::new(page(256, 128, 0)).next(usize::MAX);
        for i in 0..4000 {
            let mut data = good[i % good.len()].1.clone();
            for _ in 0..1 + i % 5 {
                let at = (usize::from(byte()) << 8 | usize::from(byte())) % data.len();
                data[at] = byte();
            }
            if i % 7 == 0 {
                data.truncate(data.len() / 2);
            }
            let p = open(&data, 128, 128);
            assert!(p.is_none_or(|p| p.len() == 128 * 128 * 4));
            open(&data, 60, 128);
        }
        for n in 0..300 {
            open(&(0..n).map(|_| byte() % 3).collect::<Vec<_>>(), 128, 128);
        }
        assert!(open(&[], 1, 1).is_none() && open(&[1, 0, 1, 2, 3], 0, 1).is_none());
        // more pixels than there is room for
        let bomb = [
            vec![PACKED, 1, 0, 0, 0, 1, 1, 1],
            compress_to_vec(&vec![0; 1 << 24], 9),
        ];
        assert!(open(&bomb.concat(), 128, 128).is_none());
    }
}
