//! Pictures in the terminal, as programs send them: iTerm2's inline
//! images (`imgcat`, `chafa -f iterm`), kitty's graphics protocol and
//! Sixel.

use base64::Engine as _;
use egui::{Color32, ColorImage};
use std::collections::HashMap;

/// The widest or highest a picture is kept: what every graphics card can
/// show.
const MAX_SIDE: usize = 2048;
/// The most pixels a picture may say it has.
const MAX_PIXELS: usize = 64 << 20;

/// A size a program asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Length {
    #[default]
    Auto,
    Cells(u32),
    Pixels(u32),
    /// Of the terminal.
    Percent(u32),
}

impl Length {
    fn parse(s: &str) -> Length {
        let n = |s: &str| s.parse::<u32>().ok().filter(|n| *n > 0);
        if let Some(p) = s.strip_suffix("px").and_then(n) {
            Length::Pixels(p)
        } else if let Some(p) = s.strip_suffix('%').and_then(n) {
            Length::Percent(p)
        } else if let Some(c) = n(s) {
            Length::Cells(c)
        } else {
            Length::Auto
        }
    }

    fn pixels(self, cell: f32, cells: u16) -> Option<f32> {
        match self {
            Length::Auto => None,
            Length::Cells(n) => Some(n as f32 * cell),
            Length::Pixels(n) => Some(n as f32),
            Length::Percent(p) => Some(p as f32 / 100.0 * cell * cells as f32),
        }
    }
}

/// How a picture is shown at the cursor.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Show {
    pub width: Length,
    pub height: Length,
    /// Fill the size asked for, whatever the picture's shape.
    pub stretch: bool,
    /// The cursor stays where it is.
    pub keep_cursor: bool,
    /// kitty's ids of the picture and of this showing of it.
    pub id: u32,
    pub placement: u32,
}

impl Show {
    /// The size in pixels of a picture of `w` by `h`, never wider than the
    /// `cols` columns that are left.
    pub fn size(&self, w: usize, h: usize, cell: (f32, f32), cols: u16, rows: u16) -> (f32, f32) {
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let (mut pw, mut ph) = match (
            self.width.pixels(cell.0, cols),
            self.height.pixels(cell.1, rows),
        ) {
            (None, None) => (w, h),
            (Some(a), None) => (a, a * h / w),
            (None, Some(b)) => (b * w / h, b),
            (Some(a), Some(b)) if self.stretch => (a, b),
            (Some(a), Some(b)) => {
                let k = (a / w).min(b / h);
                (w * k, h * k)
            }
        };
        let room = cols.max(1) as f32 * cell.0;
        if pw > room {
            ph *= room / pw;
            pw = room;
        }
        (pw.max(1.0), ph.clamp(1.0, 1000.0 * cell.1))
    }
}

/// A picture taken from the output: its pixels, the size the program gave
/// it, and how to show it.
pub struct Picture {
    pub image: ColorImage,
    pub size: (usize, usize),
    pub show: Show,
}

fn shrink(img: image::RgbaImage) -> (ColorImage, (usize, usize)) {
    let size = (img.width() as usize, img.height() as usize);
    let side = size.0.max(size.1);
    let img = if side > MAX_SIDE {
        let k = MAX_SIDE as f32 / side as f32;
        image::imageops::thumbnail(
            &img,
            ((size.0 as f32 * k) as u32).max(1),
            ((size.1 as f32 * k) as u32).max(1),
        )
    } else {
        img
    };
    let dims = [img.width() as usize, img.height() as usize];
    (ColorImage::from_rgba_unmultiplied(dims, &img), size)
}

/// PNG, JPEG, GIF (its first frame), WebP, BMP...
fn decode_file(bytes: &[u8]) -> Option<image::RgbaImage> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(MAX_PIXELS as u64 * 4);
    r.limits(limits);
    Some(r.decode().ok()?.into_rgba8())
}

fn base64(data: &[u8]) -> Option<Vec<u8>> {
    let clean: Vec<u8> = data
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(clean)
        .ok()
}

// ----- iTerm2 --------------------------------------------------------------

/// The parts of an `OSC 1337 ; MultipartFile` picture so far.
#[derive(Default)]
pub struct Iterm {
    parts: Option<(String, Vec<u8>)>,
}

/// The most base64 kept of a picture that comes in parts.
const MAX_PARTS: usize = 48 << 20;

impl Iterm {
    /// `OSC 1337`: a picture, when `body` (after `1337;`) completes one.
    pub fn osc(&mut self, body: &[u8]) -> Option<Picture> {
        if let Some(rest) = body.strip_prefix(b"File=") {
            let colon = rest.iter().position(|&b| b == b':')?;
            let args = String::from_utf8_lossy(&rest[..colon]).into_owned();
            return iterm_picture(&args, &rest[colon + 1..]);
        }
        if let Some(rest) = body.strip_prefix(b"MultipartFile=") {
            self.parts = Some((String::from_utf8_lossy(rest).into_owned(), Vec::new()));
        } else if let Some(rest) = body.strip_prefix(b"FilePart=") {
            if let Some((_, data)) = &mut self.parts {
                if data.len() + rest.len() > MAX_PARTS {
                    self.parts = None;
                } else {
                    data.extend(rest);
                }
            }
        } else if body == b"FileEnd" {
            let (args, data) = self.parts.take()?;
            return iterm_picture(&args, &data);
        }
        None
    }
}

fn iterm_picture(args: &str, data: &[u8]) -> Option<Picture> {
    let mut show = Show::default();
    let mut inline = false;
    for (k, v) in args.split(';').filter_map(|a| a.split_once('=')) {
        match k {
            "inline" => inline = v == "1",
            "width" => show.width = Length::parse(v),
            "height" => show.height = Length::parse(v),
            "preserveAspectRatio" => show.stretch = v == "0",
            "doNotMoveCursor" => show.keep_cursor = v == "1",
            _ => {}
        }
    }
    // without inline it is a file to download: not taken
    if !inline {
        return None;
    }
    let (image, size) = shrink(decode_file(&base64(data)?)?);
    Some(Picture { image, size, show })
}

// ----- kitty ---------------------------------------------------------------

/// What a kitty command asks for.
pub enum Kitty {
    Show(Picture),
    /// Take showings away: of this picture (and placement), or all.
    Delete {
        id: Option<u32>,
        placement: u32,
    },
}

/// The pictures a program has sent, and one that is still coming.
#[derive(Default)]
pub struct KittyStore {
    coming: Option<(HashMap<char, String>, Vec<u8>)>,
    sent: Vec<(u32, ColorImage, (usize, usize))>,
}

/// The pictures kept to be shown again.
const MAX_SENT: usize = 32;

impl KittyStore {
    /// A command (after the `G`): what to do, and the answer to send.
    pub fn command(&mut self, body: &[u8]) -> (Option<Kitty>, Option<Vec<u8>>) {
        let split = body.iter().position(|&b| b == b';').unwrap_or(body.len());
        let keys: HashMap<char, String> = String::from_utf8_lossy(&body[..split])
            .split(',')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                Some((k.chars().next()?, v.to_string()))
            })
            .collect();
        let payload = body.get(split + 1..).unwrap_or_default();
        let more = keys.get(&'m').is_some_and(|m| m == "1");
        let (keys, data) = match self.coming.take() {
            // the next part of a picture: only `m` and `q` are given
            Some((first, mut data)) if !keys.contains_key(&'a') => {
                if data.len() + payload.len() > MAX_PARTS {
                    return (None, None);
                }
                data.extend(payload);
                (first, data)
            }
            _ => (keys, payload.to_vec()),
        };
        if more {
            self.coming = Some((keys, data));
            return (None, None);
        }
        let num = |k: char| {
            keys.get(&k)
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0)
        };
        let id = num('i');
        let quiet = num('q');
        let answer = |result: Result<(), &str>| {
            let silent = match result {
                Ok(()) => quiet >= 1,
                Err(_) => quiet >= 2,
            };
            (id != 0 && !silent).then(|| {
                let text = result.err().unwrap_or("OK");
                format!("\x1b_Gi={id};{text}\x1b\\").into_bytes()
            })
        };
        let show = Show {
            width: match num('c') {
                0 => Length::Auto,
                n => Length::Cells(n),
            },
            height: match num('r') {
                0 => Length::Auto,
                n => Length::Cells(n),
            },
            stretch: true,
            keep_cursor: num('C') == 1,
            id,
            placement: num('p'),
        };
        match keys.get(&'a').map(String::as_str).unwrap_or("t") {
            action @ ("t" | "T" | "q") => {
                let (image, size) = match kitty_pixels(&keys, &data) {
                    Ok(p) => shrink(p),
                    Err(e) => return (None, answer(Err(e))),
                };
                if action == "q" {
                    return (None, answer(Ok(())));
                }
                if id != 0 {
                    self.sent.retain(|s| s.0 != id);
                    if self.sent.len() >= MAX_SENT {
                        self.sent.remove(0);
                    }
                    self.sent.push((id, image.clone(), size));
                }
                let shown = (action == "T").then_some(Kitty::Show(Picture { image, size, show }));
                (shown, answer(Ok(())))
            }
            "p" => match self.sent.iter().find(|s| s.0 == id) {
                Some((_, image, size)) => (
                    Some(Kitty::Show(Picture {
                        image: image.clone(),
                        size: *size,
                        show,
                    })),
                    answer(Ok(())),
                ),
                None => (None, answer(Err("ENOENT:no such picture"))),
            },
            "d" => {
                let what = keys.get(&'d').map(String::as_str).unwrap_or("a");
                let kitty = match what {
                    "a" | "A" => Some(Kitty::Delete {
                        id: None,
                        placement: 0,
                    }),
                    "i" | "I" => Some(Kitty::Delete {
                        id: Some(id),
                        placement: num('p'),
                    }),
                    _ => None,
                };
                match what {
                    "A" => self.sent.clear(),
                    "I" => self.sent.retain(|s| s.0 != id),
                    _ => {}
                }
                (kitty, None)
            }
            _ => (None, answer(Err("ENOTSUP:not supported"))),
        }
    }
}

fn kitty_pixels(
    keys: &HashMap<char, String>,
    data: &[u8],
) -> Result<image::RgbaImage, &'static str> {
    // files and shared memory are left alone: a program on another
    // computer could name any file of this one
    if keys.get(&'t').is_some_and(|t| t != "d") {
        return Err("ENOTSUP:only direct transmission is supported");
    }
    let mut bytes = base64(data).ok_or("EINVAL:not base64")?;
    if keys.get(&'o').is_some_and(|o| o == "z") {
        bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bytes, MAX_PIXELS * 4)
            .map_err(|_| "EINVAL:not zlib")?;
    }
    let num = |k: char| {
        keys.get(&k)
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let (w, h) = (num('s'), num('v'));
    let pixels = w as usize * h as usize;
    let full = match keys.get(&'f').map(String::as_str).unwrap_or("32") {
        "100" => decode_file(&bytes).ok_or("EBADPNG:not a picture")?,
        "24" if pixels > 0 && pixels <= MAX_PIXELS && bytes.len() >= pixels * 3 => {
            let rgba = bytes[..pixels * 3]
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|&[r, g, b]| [r, g, b, 255])
                .collect();
            image::RgbaImage::from_raw(w, h, rgba).ok_or("EINVAL:size")?
        }
        "32" if pixels > 0 && pixels <= MAX_PIXELS && bytes.len() >= pixels * 4 => {
            bytes.truncate(pixels * 4);
            image::RgbaImage::from_raw(w, h, bytes).ok_or("EINVAL:size")?
        }
        _ => return Err("EINVAL:size or format"),
    };
    // the part of the picture to show
    let (x, y) = (num('x').min(full.width()), num('y').min(full.height()));
    let part = |n: u32, all: u32| if n == 0 { all } else { n.min(all) };
    let (cw, ch) = (
        part(num('w'), full.width() - x),
        part(num('h'), full.height() - y),
    );
    if (cw, ch) == full.dimensions() || cw == 0 || ch == 0 {
        return Ok(full);
    }
    Ok(image::imageops::crop_imm(&full, x, y, cw, ch).to_image())
}

// ----- Sixel ---------------------------------------------------------------

/// A Sixel picture: the device control string between `ESC P` and `ESC \`.
pub fn sixel(dcs: &[u8]) -> Option<Picture> {
    let q = dcs.iter().position(|&b| b == b'q')?;
    if !dcs[..q].iter().all(|b| b.is_ascii_digit() || *b == b';') {
        return None;
    }
    let data = &dcs[q + 1..];
    // the VT340's 16 colours, until the picture sets its own
    const START: [u32; 16] = [
        0x000000, 0x3333CC, 0xCC2121, 0x33CC33, 0xCC33CC, 0x33CCCC, 0xCCCC33, 0x878787, 0x424242,
        0x545499, 0x994242, 0x549954, 0x995499, 0x549999, 0x999954, 0xCCCCCC,
    ];
    let mut colours: Vec<Color32> = (0..1024)
        .map(|i| {
            let c = START[i % 16];
            Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
        })
        .collect();
    let mut rows: Vec<Vec<Color32>> = Vec::new();
    let mut colour = colours[0];
    let (mut x, mut y, mut width, mut declared) = (0usize, 0usize, 0usize, 0usize);
    let mut total = 0usize;
    let mut i = 0;
    let numbers = |i: &mut usize| {
        let mut v: Vec<usize> = vec![0];
        while let Some(&b) = data.get(*i) {
            match b {
                b'0'..=b'9' => {
                    let n = v.last_mut().expect("one");
                    *n = (*n * 10 + (b - b'0') as usize).min(100_000);
                }
                b';' if v.len() < 8 => v.push(0),
                _ => break,
            }
            *i += 1;
        }
        v
    };
    while i < data.len() {
        let b = data[i];
        i += 1;
        let mut repeat = 1;
        let mut six = b;
        match b {
            b'"' => {
                let v = numbers(&mut i);
                if v.len() >= 4 {
                    width = width.max(v[2].min(16_384));
                    declared = v[3].min(16_384);
                }
                continue;
            }
            b'#' => {
                let v = numbers(&mut i);
                let n = v[0].min(colours.len() - 1);
                if v.len() >= 5 {
                    let pc = |n: usize| (n.min(100) * 255 / 100) as u8;
                    colours[n] = if v[1] == 1 {
                        hls(v[2], v[3], v[4])
                    } else {
                        Color32::from_rgb(pc(v[2]), pc(v[3]), pc(v[4]))
                    };
                }
                colour = colours[n];
                continue;
            }
            b'$' => {
                x = 0;
                continue;
            }
            b'-' => {
                x = 0;
                y += 6;
                if y > 16_384 {
                    break;
                }
                continue;
            }
            b'!' => {
                repeat = numbers(&mut i)[0].clamp(1, 16_384);
                match data.get(i) {
                    Some(&s) => six = s,
                    None => break,
                }
                i += 1;
            }
            _ => {}
        }
        if !(b'?'..=b'~').contains(&six) {
            continue;
        }
        let bits = six - b'?';
        let end = (x + repeat).min(16_384);
        for bit in 0..6 {
            if bits & (1 << bit) == 0 {
                continue;
            }
            let r = y + bit;
            if rows.len() <= r {
                rows.resize(r + 1, Vec::new());
            }
            let row = &mut rows[r];
            if row.len() < end {
                total += end - row.len();
                if total > MAX_PIXELS {
                    return None;
                }
                row.resize(end, Color32::TRANSPARENT);
            }
            row[x..end].fill(colour);
        }
        x = end;
        width = width.max(x);
    }
    let height = rows.len().max(declared);
    if width == 0 || height == 0 || width * height > MAX_PIXELS {
        return None;
    }
    let mut raw = vec![0u8; width * height * 4];
    for (r, row) in rows.iter().enumerate() {
        for (c, p) in row.iter().enumerate() {
            raw[(r * width + c) * 4..][..4].copy_from_slice(&p.to_array());
        }
    }
    let (image, size) = shrink(image::RgbaImage::from_raw(
        width as u32,
        height as u32,
        raw,
    )?);
    Some(Picture {
        image,
        size,
        show: Show::default(),
    })
}

/// DEC's hue (blue at 0), lightness and saturation.
fn hls(h: usize, l: usize, s: usize) -> Color32 {
    let h = ((h + 240) % 360) as f32 / 60.0;
    let (l, s) = (l.min(100) as f32 / 100.0, s.min(100) as f32 / 100.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(to(r), to(g), to(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> String {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    }

    #[test]
    fn iterm_pictures() {
        let mut t = Iterm::default();
        let p = t
            .osc(format!("File=name=eA==;inline=1;width=4;height=50%:{}", png(3, 2)).as_bytes())
            .unwrap();
        assert_eq!(p.size, (3, 2));
        assert_eq!(p.show.width, Length::Cells(4));
        assert_eq!(p.show.height, Length::Percent(50));
        assert!(t
            .osc(format!("File=inline=0:{}", png(1, 1)).as_bytes())
            .is_none());
        assert!(t.osc(b"File=inline=1:!!").is_none());
        // in parts
        let data = png(5, 5);
        let (a, b) = data.split_at(10);
        assert!(t.osc(b"MultipartFile=inline=1").is_none());
        assert!(t.osc(format!("FilePart={a}").as_bytes()).is_none());
        assert!(t.osc(format!("FilePart={b}").as_bytes()).is_none());
        assert_eq!(t.osc(b"FileEnd").unwrap().size, (5, 5));
    }

    #[test]
    fn kitty_commands() {
        let mut k = KittyStore::default();
        // raw pixels in two parts
        let data = base64::engine::general_purpose::STANDARD.encode([9u8; 2 * 2 * 3]);
        let (a, b) = data.split_at(8);
        let (r, _) = k.command(format!("a=T,f=24,s=2,v=2,i=7,m=1;{a}").as_bytes());
        assert!(r.is_none());
        let (r, answer) = k.command(format!("m=0;{b}").as_bytes());
        let Some(Kitty::Show(p)) = r else { panic!() };
        assert_eq!(p.size, (2, 2));
        assert_eq!(answer.unwrap(), b"\x1b_Gi=7;OK\x1b\\");
        // shown again, and asked about
        let (r, _) = k.command(b"a=p,i=7,c=3");
        assert!(matches!(r, Some(Kitty::Show(p)) if p.show.width == Length::Cells(3)));
        let (r, answer) = k.command(b"a=q,i=31,s=1,v=1,f=24;AAAA");
        assert!(r.is_none());
        assert_eq!(answer.unwrap(), b"\x1b_Gi=31;OK\x1b\\");
        // no file of this computer is read
        let (r, answer) = k.command(b"a=T,i=2,t=f,f=100;L2V0Yy9wYXNzd2Q=");
        assert!(r.is_none());
        assert!(answer.unwrap().starts_with(b"\x1b_Gi=2;ENOTSUP"));
        let (r, _) = k.command(b"a=d,d=I,i=7");
        assert!(matches!(r, Some(Kitty::Delete { id: Some(7), .. })));
        assert!(k.command(b"a=p,i=7").0.is_none());
    }

    #[test]
    fn sixels() {
        // two columns of red, then green under them
        let p = sixel(b"0;1q\"1;1;2;12#1;2;100;0;0!2~-#2;2;0;100;0~~").unwrap();
        assert_eq!(p.size, (2, 12));
        assert_eq!(p.image.pixels()[0], Color32::from_rgb(255, 0, 0));
        assert_eq!(p.image.pixels()[2 * 6], Color32::from_rgb(0, 255, 0));
        assert!(sixel(b"+q544e").is_none());
        assert!(sixel(b"q").is_none());
        assert_eq!(hls(120, 50, 100), Color32::from_rgb(255, 0, 0));
    }

    #[test]
    fn sizes() {
        let cell = (10.0, 20.0);
        let show = |width, height| Show {
            width,
            height,
            ..Default::default()
        };
        let auto = show(Length::Auto, Length::Auto);
        assert_eq!(auto.size(100, 50, cell, 80, 24), (100.0, 50.0));
        // no wider than the room there is
        assert_eq!(auto.size(1000, 500, cell, 50, 24), (500.0, 250.0));
        let w = show(Length::Cells(10), Length::Auto);
        assert_eq!(w.size(200, 100, cell, 80, 24), (100.0, 50.0));
        let both = show(Length::Cells(10), Length::Cells(10));
        assert_eq!(both.size(200, 100, cell, 80, 24), (100.0, 50.0));
    }
}
