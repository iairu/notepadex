//! X11: the picture of the root window, and the pointer drawn into it.

use super::{named, Screen};
use crate::{fit, tiles::shrink, Frame};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, VisualClass, Window};
use x11rb::rust_connection::RustConnection;

struct Place {
    x: i32,
    y: i32,
    width: usize,
    height: usize,
}

fn connect() -> Result<(RustConnection, Window), String> {
    let (c, n) = x11rb::connect(None).map_err(|e| format!("the display cannot be reached: {e}"))?;
    let root = c.setup().roots[n].root;
    Ok((c, root))
}

/// The monitors by their names, the main one first.
fn monitors(c: &RustConnection, root: Window) -> Result<Vec<(String, Place)>, ReplyError> {
    let version = c.randr_query_version(1, 5)?.reply()?;
    let mut all = Vec::new();
    if (version.major_version, version.minor_version) >= (1, 5) {
        let mut found = c.randr_get_monitors(root, true)?.reply()?.monitors;
        found.sort_by_key(|m| !m.primary);
        for m in found {
            let name = c.get_atom_name(m.name)?.reply()?.name;
            let place = Place {
                x: m.x.into(),
                y: m.y.into(),
                width: m.width.into(),
                height: m.height.into(),
            };
            all.push((String::from_utf8_lossy(&name).into_owned(), place));
        }
    }
    if all.is_empty() {
        let all_of_it = c.get_geometry(root)?.reply()?;
        let place = Place {
            x: 0,
            y: 0,
            width: all_of_it.width.into(),
            height: all_of_it.height.into(),
        };
        all.push(("all".into(), place));
    }
    Ok(all)
}

pub fn screens() -> Result<Vec<Screen>, String> {
    let (c, root) = connect()?;
    let all = monitors(&c, root).map_err(|e| e.to_string())?;
    let screen = |(n, (id, p)): (usize, (String, Place))| Screen {
        id,
        name: named(n, p.width, p.height, n == 0),
    };
    Ok(all.into_iter().enumerate().map(screen).collect())
}

pub struct Eye {
    c: RustConnection,
    root: Window,
    name: String,
    /// Where the bytes of red, green and blue are.
    order: [usize; 3],
    pointer: bool,
}

impl Eye {
    pub fn open(name: &str) -> Result<Eye, String> {
        let (c, root) = connect()?;
        let order = order(&c, root).ok_or("the display has colours that cannot be read")?;
        // (the pointer needs it, and the version has to be asked for once)
        let pointer = c.xfixes_query_version(2, 0);
        let pointer = pointer.is_ok_and(|v| v.reply().is_ok());
        Ok(Eye {
            c,
            root,
            name: name.into(),
            order,
            pointer,
        })
    }

    pub fn look(&mut self) -> Result<Option<Frame>, String> {
        let all = monitors(&self.c, self.root).map_err(|e| e.to_string())?;
        let Some((_, p)) = all.into_iter().find(|m| m.0 == self.name) else {
            return Err("the screen was unplugged".into());
        };
        if p.width == 0 || p.height == 0 {
            return Ok(None);
        }
        let (x, y) = (p.x as i16, p.y as i16);
        let (w, h) = (p.width as u16, p.height as u16);
        let all = ImageFormat::Z_PIXMAP;
        let image = self.c.get_image(all, self.root, x, y, w, h, u32::MAX);
        let image = match image.map_err(|e| e.to_string())?.reply() {
            Ok(i) => i,
            // the size of the screen changes at this moment
            Err(ReplyError::X11Error(_)) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut pixels = image.data;
        if pixels.len() != p.width * p.height * 4 {
            return Ok(None);
        }
        let [r, g, b] = self.order;
        for p in pixels.as_chunks_mut::<4>().0 {
            *p = [p[r], p[g], p[b], 255];
        }
        let mut frame = Frame {
            width: p.width,
            height: p.height,
            pixels,
        };
        if self.pointer {
            self.point(&mut frame, &p);
        }
        let (width, height) = fit(p.width, p.height);
        Ok(Some(match (width, height) == (p.width, p.height) {
            true => frame,
            false => shrink(&frame, width, height),
        }))
    }

    /// Draws the mouse pointer.
    fn point(&self, f: &mut Frame, screen: &Place) {
        let image = self.c.xfixes_get_cursor_image();
        let Some(i) = image.ok().and_then(|i| i.reply().ok()) else {
            return;
        };
        let left = i32::from(i.x) - i32::from(i.xhot) - screen.x;
        let top = i32::from(i.y) - i32::from(i.yhot) - screen.y;
        for (n, colour) in i.cursor_image.iter().enumerate() {
            let x = left + (n % usize::from(i.width).max(1)) as i32;
            let y = top + (n / usize::from(i.width).max(1)) as i32;
            if x < 0 || y < 0 || x as usize >= f.width || y as usize >= f.height {
                continue;
            }
            // the colours are multiplied with how opaque they are already
            let [b, g, r, a] = colour.to_le_bytes();
            let at = (y as usize * f.width + x as usize) * 4;
            for (under, over) in f.pixels[at..at + 3].iter_mut().zip([r, g, b]) {
                let rest = u32::from(*under) * u32::from(255 - a) / 255;
                *under = (rest + u32::from(over)).min(255) as u8;
            }
        }
    }
}

/// Which byte of a pixel is red, green and blue; None when a pixel is not
/// four bytes with one for each.
fn order(c: &RustConnection, root: Window) -> Option<[usize; 3]> {
    let setup = c.setup();
    let screen = setup.roots.iter().find(|r| r.root == root)?;
    let format = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == screen.root_depth)?;
    let mut visuals = screen.allowed_depths.iter().flat_map(|d| &d.visuals);
    let v = visuals.find(|v| v.visual_id == screen.root_visual)?;
    if format.bits_per_pixel != 32 || v.class != VisualClass::TRUE_COLOR {
        return None;
    }
    let byte = |mask: u32| {
        let n = mask.trailing_zeros() as usize / 8;
        let whole = mask == 0xff << (8 * n);
        let last_first = setup.image_byte_order == ImageOrder::MSB_FIRST;
        whole.then_some(if last_first { 3 - n } else { n })
    };
    Some([byte(v.red_mask)?, byte(v.green_mask)?, byte(v.blue_mask)?])
}
