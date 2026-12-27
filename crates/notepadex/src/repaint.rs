//! Draws again only what changed in the window.
//!
//! egui makes the whole window anew for every frame, and eframe draws all of
//! it, also when one letter was typed. Without a graphics card that is most
//! of the time between a key and its letter on the screen. So the last
//! picture of the window is kept in a framebuffer: the shapes of a frame are
//! compared with those of the picture ([`pair`]), only the places where they
//! differ are drawn again, and the picture is copied to the window.
//!
//! [`Repaint`] hands eframe one shape in place of all the others, a callback
//! that does this. Other windows (dialogs, torn-off tabs) and frames with
//! callbacks of their own are drawn by eframe as usual, and so is everything
//! where OpenGL is too old to copy a framebuffer.

use eframe::egui_glow;
use eframe::glow::{self, HasContext as _};
use egui::epaint::{ClippedShape, PaintCallback, Primitive};
use egui::{pos2, Rect, Shape, TextureId, ViewportId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Shapes looked ahead to find where two frames are the same again.
const AHEAD: usize = 48;
/// Places that are not found again before the rest counts as changed.
const LOST: usize = 4;
/// Rectangles drawn one by one; more are joined.
const RECTS: usize = 6;
/// Rectangles compared with each other to find those to join.
const NEAR: usize = 16;
/// The changed triangles of a mesh are looked at together in squares of this
/// size, in points.
const SQUARE: f32 = 64.0;
/// Around a shape, in pixels: its soft edges, and rounding.
const EDGE: f32 = 2.0;

/// A rectangle in pixels, from the top left corner of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Px {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Px {
    const NONE: Px = Px {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    fn area(self) -> i64 {
        if self.is_empty() {
            return 0;
        }
        i64::from(self.right - self.left) * i64::from(self.bottom - self.top)
    }

    fn and(self, o: Px) -> Px {
        Px {
            left: self.left.max(o.left),
            top: self.top.max(o.top),
            right: self.right.min(o.right),
            bottom: self.bottom.min(o.bottom),
        }
    }

    fn join(self, o: Px) -> Px {
        Px {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }

    /// Rounded as the painter rounds clip rectangles.
    fn of_clip(r: Rect, scale: f32) -> Px {
        Px {
            left: (r.min.x * scale).round() as i32,
            top: (r.min.y * scale).round() as i32,
            right: (r.max.x * scale).round() as i32,
            bottom: (r.max.y * scale).round() as i32,
        }
    }

    fn points(self, scale: f32) -> Rect {
        Rect::from_min_max(
            pos2(self.left as f32 / scale, self.top as f32 / scale),
            pos2(self.right as f32 / scale, self.bottom as f32 / scale),
        )
    }
}

/// Where a shape may leave a mark.
fn bounds(s: &ClippedShape, scale: f32) -> Px {
    let mut r = s.shape.visual_bounding_rect();
    if let Shape::Text(t) = &s.shape {
        if !t.underline.is_empty() {
            let line = t.galley.rect.expand(t.underline.width);
            r |= line
                .rotate_bb(egui::emath::Rot2::from_angle(t.angle))
                .translate(t.pos.to_vec2());
        }
    }
    place(r, s, scale)
}

/// The pixels of `r`, a part of the shape `s`.
fn place(r: Rect, s: &ClippedShape, scale: f32) -> Px {
    if !r.is_finite() || r.is_negative() {
        return Px::NONE;
    }
    let r = s.transform_after_tessellation * r;
    let mark = Px {
        left: (r.min.x * scale - EDGE).floor() as i32,
        top: (r.min.y * scale - EDGE).floor() as i32,
        right: (r.max.x * scale + EDGE).ceil() as i32,
        bottom: (r.max.y * scale + EDGE).ceil() as i32,
    };
    mark.and(Px::of_clip(s.clip_rect, scale))
}

/// Whether two shapes leave the same marks. Text and pictures mostly are
/// the very same as in the frame before, which is seen without reading them.
fn same(a: &ClippedShape, b: &ClippedShape) -> bool {
    if a.clip_rect != b.clip_rect
        || a.transform_after_tessellation != b.transform_after_tessellation
    {
        return false;
    }
    match (&a.shape, &b.shape) {
        (Shape::Text(x), Shape::Text(y)) => {
            x.pos == y.pos
                && x.fallback_color == y.fallback_color
                && x.override_text_color == y.override_text_color
                && x.opacity_factor == y.opacity_factor
                && x.angle == y.angle
                && x.underline == y.underline
                && (Arc::ptr_eq(&x.galley, &y.galley) || x.galley == y.galley)
        }
        (Shape::Mesh(x), Shape::Mesh(y)) => Arc::ptr_eq(x, y) || x == y,
        (x, y) => x == y,
    }
}

/// For each of `new`, the one of `old` it is the same as. The pairs are in
/// the same order on both sides, so what is not in a pair is all that can
/// make the pictures differ.
fn pair<T, U>(old: &[T], new: &[U], same: impl Fn(&T, &U) -> bool) -> Vec<Option<usize>> {
    let mut pairs = vec![None; new.len()];
    let (mut i, mut j, mut lost) = (0, 0, 0);
    while i < old.len() && j < new.len() {
        if same(&old[i], &new[j]) {
            pairs[j] = Some(i);
            i += 1;
            j += 1;
            continue;
        }
        // the nearest place where two in a row are the same again
        let fits = |a: usize, b: usize| {
            a < old.len()
                && b < new.len()
                && same(&old[a], &new[b])
                && (a + 1 >= old.len() || b + 1 >= new.len() || same(&old[a + 1], &new[b + 1]))
        };
        let next = (1..=AHEAD)
            .flat_map(|d| (0..=d).map(move |a| (a, d - a)))
            .find(|&(a, b)| fits(i + a, j + b));
        match next {
            Some((a, b)) => {
                i += a;
                j += b;
            }
            None => {
                lost += 1;
                if lost == LOST {
                    break;
                }
                i += 1;
                j += 1;
            }
        }
    }
    pairs
}

/// Where a mesh is not what it was, when that is a part of it: the
/// triangles between those that both begin and both end with. The minimap is
/// one mesh, of which a key changes one line. The sparks of Power Mode are one
/// too: far from each other, they are several places and not all between them.
fn mesh_change(old: &ClippedShape, new: &ClippedShape, scale: f32) -> Option<Vec<Px>> {
    let (Shape::Mesh(a), Shape::Mesh(b)) = (&old.shape, &new.shape) else {
        return None;
    };
    if a.texture_id != b.texture_id
        || old.clip_rect != new.clip_rect
        || old.transform_after_tessellation != new.transform_after_tessellation
    {
        return None;
    }
    let corners = |m: &egui::Mesh, t: &[u32; 3]| [0, 1, 2].map(|i| m.vertices[t[i] as usize]);
    let (ta, tb) = (
        a.indices.as_chunks().0.iter(),
        b.indices.as_chunks().0.iter(),
    );
    let least = ta.len().min(tb.len());
    let equal = |(x, y): &(&[u32; 3], &[u32; 3])| corners(a, x) == corners(b, y);
    let first = ta.clone().zip(tb.clone()).take_while(equal).count();
    let last = (ta.clone().rev().zip(tb.clone().rev()))
        .take(least - first)
        .take_while(equal)
        .count();
    // in the order they are found, so that the same frame is drawn the same way
    let mut squares: HashMap<[i32; 2], usize> = HashMap::new();
    let mut rects: Vec<Rect> = Vec::new();
    for (m, t) in [(a, ta), (b, tb)] {
        let n = t.len();
        for t in t.take(n - last).skip(first) {
            let mut r = Rect::NOTHING;
            corners(m, t).iter().for_each(|v| r.extend_with(v.pos));
            let square = [r.center().x, r.center().y].map(|x| (x / SQUARE).floor() as i32);
            let at = *squares.entry(square).or_insert_with(|| {
                rects.push(r);
                rects.len() - 1
            });
            rects[at] |= r;
        }
    }
    Some(joined(
        rects.into_iter().map(|r| place(r, new, scale)).collect(),
    ))
}

/// The two of `rects` that waste the least when they are one, and how much.
fn nearest(rects: &[Px]) -> Option<(i64, usize, usize)> {
    let mut best: Option<(i64, usize, usize)> = None;
    for a in 0..rects.len() {
        for b in a + 1..rects.len() {
            let waste = rects[a].join(rects[b]).area() - rects[a].area() - rects[b].area();
            if best.is_none_or(|(w, ..)| waste < w) {
                best = Some((waste, a, b));
            }
        }
    }
    best
}

/// Joins rectangles that are drawn faster as one.
fn joined(all: Vec<Px>) -> Vec<Px> {
    // joins two of `rects` if there are more than `most`, or if little is
    // wasted: up to `waste`
    fn join(rects: &mut Vec<Px>, most: usize, waste: i64) -> bool {
        match nearest(rects) {
            Some((w, a, b)) if w <= waste || rects.len() > most => {
                let other = rects.swap_remove(b);
                rects[a] = rects[a].join(other);
                true
            }
            _ => false,
        }
    }
    let mut rects: Vec<Px> = Vec::with_capacity(NEAR + 1);
    for r in all.into_iter().filter(|r| !r.is_empty()) {
        rects.push(r);
        // every pair of hundreds, as when all lines scroll, would take
        // longer than what it saves
        if rects.len() > NEAR {
            join(&mut rects, NEAR, 0);
        }
    }
    while join(&mut rects, RECTS, 2_000) {}
    rects
}

/// The shapes in the order they are drawn, without groups.
fn flat(shapes: Vec<ClippedShape>) -> Vec<ClippedShape> {
    fn add(s: ClippedShape, out: &mut Vec<ClippedShape>) {
        match s.shape {
            Shape::Noop => {}
            Shape::Vec(all) => {
                for shape in all {
                    let part = ClippedShape {
                        clip_rect: s.clip_rect,
                        shape,
                        transform_after_tessellation: s.transform_after_tessellation,
                    };
                    add(part, out);
                }
            }
            _ if s.clip_rect.is_positive() => out.push(s),
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(shapes.len());
    shapes.into_iter().for_each(|s| add(s, &mut out));
    out
}

fn draws_itself(s: &Shape) -> bool {
    match s {
        Shape::Callback(_) => true,
        Shape::Vec(all) => all.iter().any(draws_itself),
        _ => false,
    }
}

static CHECK: AtomicBool = AtomicBool::new(false);

/// The textures that changed since the last picture.
#[derive(Default)]
struct Changed {
    /// The font's letters are in other places.
    all: bool,
    ids: HashSet<TextureId>,
}

/// Where the picture of the window is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kept {
    /// In a framebuffer of its own, which is copied to the window: what is
    /// in the window's own after it was shown is up to the driver.
    Copy,
    /// In the window's own. Mesa without a graphics card on X11 has only
    /// one, and copies it to the screen. It is lost when OpenGL goes to
    /// another window, so that is for the main window alone.
    Window,
    /// Nowhere (the framebuffer can't be drawn to): all is drawn each time.
    Nowhere,
}

/// The picture of the window.
struct Picture {
    painter: egui_glow::Painter,
    frame: glow::Framebuffer,
    texture: glow::Texture,
    size: [u32; 2],
    scale: f32,
    kept: Kept,
    /// What is in it, and where.
    shapes: Vec<(ClippedShape, Px)>,
    /// `painter`'s names of eframe's textures.
    textures: HashMap<glow::Texture, TextureId>,
}

thread_local! {
    // never dropped by hand: it ends with the OpenGL context
    static PICTURE: RefCell<Option<std::mem::ManuallyDrop<Picture>>> = const { RefCell::new(None) };
}

impl Picture {
    fn new(gl: &Arc<glow::Context>, kept: Kept) -> Result<Picture, String> {
        let painter =
            egui_glow::Painter::new(gl.clone(), "", None, DITHERING).map_err(|e| e.to_string())?;
        // SAFETY: the context is current while a frame is painted
        let (frame, texture) = unsafe { (gl.create_framebuffer()?, gl.create_texture()?) };
        Ok(Picture {
            painter,
            frame,
            texture,
            size: [0, 0],
            scale: 0.0,
            kept,
            shapes: Vec::new(),
            textures: HashMap::new(),
        })
    }

    /// Gets ready to draw a window of this size.
    fn begin(&mut self, gl: &glow::Context, kept: Kept, size: [u32; 2]) {
        if self.kept != kept && self.kept != Kept::Nowhere {
            // SAFETY: the context is current while a frame is painted
            unsafe { gl.draw_buffer(glow::BACK) };
            self.kept = kept;
            self.shapes.clear();
            self.size = [0, 0];
        }
        let resized = self.size != size;
        if resized {
            self.size = size;
            self.shapes.clear();
        }
        if self.kept == Kept::Window {
            // SAFETY: the context is current while a frame is painted
            unsafe { gl.draw_buffer(glow::BACK) };
        }
        if self.kept != Kept::Copy {
            return;
        }
        // SAFETY: names of this context, which is current
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.frame));
            if resized {
                gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
                // windows are BGRA mostly, and what has the same order is
                // copied without a shader
                let order = if gl.version().is_embedded {
                    glow::RGBA
                } else {
                    glow::BGRA
                };
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    size[0] as i32,
                    size[1] as i32,
                    0,
                    order,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                for filter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, filter, glow::NEAREST as i32);
                }
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.texture),
                    0,
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    self.kept = Kept::Nowhere;
                    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                }
            }
        }
    }

    /// Brings it to the window.
    fn end(&self, gl: &glow::Context) {
        match self.kept {
            Kept::Copy => {}
            // eframe clears the window before each frame: not this one
            // SAFETY: as above
            Kept::Window => return unsafe { gl.draw_buffer(glow::NONE) },
            Kept::Nowhere => return,
        }
        let [w, h] = self.size.map(|n| n as i32);
        // SAFETY: as above
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.frame));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
            gl.blit_framebuffer(
                0,
                0,
                w,
                h,
                0,
                0,
                w,
                h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }

    /// Where the picture is not what `new` looks like, and `new` with the
    /// place of each.
    fn compare(
        &mut self,
        new: Vec<ClippedShape>,
        scale: f32,
        changed: &Changed,
    ) -> (Vec<Px>, Vec<(ClippedShape, Px)>) {
        let all = Px {
            left: 0,
            top: 0,
            right: self.size[0] as i32,
            bottom: self.size[1] as i32,
        };
        let old = std::mem::take(&mut self.shapes);
        let whole =
            changed.all || self.kept == Kept::Nowhere || old.is_empty() || self.scale != scale;
        self.scale = scale;
        let pairs = if whole {
            vec![None; new.len()]
        } else {
            pair(&old, &new, |(a, _), b| {
                same(a, b) && !changed.ids.contains(&b.shape.texture_id())
            })
        };
        let mut kept = vec![false; old.len()];
        for i in pairs.iter().flatten() {
            kept[*i] = true;
        }
        let mut damage = Vec::new();
        // the one of `old` that would be next
        let mut next = 0;
        let new: Vec<_> = new
            .into_iter()
            .zip(pairs)
            .map(|(s, with)| {
                if let Some(i) = with {
                    next = i + 1;
                    return (s, old[i].1);
                }
                let place = bounds(&s, scale).and(all);
                let part = (old.get(next))
                    .filter(|_| {
                        !whole && !kept[next] && !changed.ids.contains(&s.shape.texture_id())
                    })
                    .and_then(|(o, _)| mesh_change(o, &s, scale));
                if let Some(part) = part {
                    kept[next] = true;
                    next += 1;
                    damage.extend(part.into_iter().map(|r| r.and(all)));
                } else {
                    damage.push(place);
                }
                (s, place)
            })
            .collect();
        if whole {
            return (vec![all], new);
        }
        damage.extend(old.iter().zip(kept).filter(|(_, k)| !k).map(|(o, _)| o.1));
        // very many: most of the window changed
        if damage.len() > 200 {
            let one = damage.iter().filter(|r| !r.is_empty()).copied();
            damage = one.reduce(Px::join).into_iter().collect();
        }
        (joined(damage), new)
    }

    /// Draws the part `place` of the window.
    fn draw(&mut self, ctx: &egui::Context, eframe: &egui_glow::Painter, place: Px) {
        let gl = eframe.gl();
        let h = self.size[1] as i32;
        // SAFETY: as above
        unsafe {
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(
                place.left,
                h - place.bottom,
                place.right - place.left,
                place.bottom - place.top,
            );
            let [r, g, b, a] = clear_color();
            gl.clear_color(r, g, b, a);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        let shapes = self
            .shapes
            .iter()
            .filter(|(_, at)| !at.and(place).is_empty())
            .map(|(s, _)| ClippedShape {
                clip_rect: Px::of_clip(s.clip_rect, self.scale)
                    .and(place)
                    .points(self.scale),
                ..s.clone()
            })
            .collect();
        let mut primitives = ctx.tessellate(shapes, self.scale);
        for p in &mut primitives {
            if let Primitive::Mesh(mesh) = &mut p.primitive {
                let Some(native) = eframe.texture(mesh.texture_id) else {
                    continue;
                };
                let painter = &mut self.painter;
                mesh.texture_id = *self
                    .textures
                    .entry(native)
                    .or_insert_with(|| painter.register_native_texture(native));
            }
        }
        self.painter
            .paint_primitives(self.size, self.scale, &primitives);
    }
}

/// `NOTEPADEX_REPAINT=check`: draws all of it too, and tells where that is
/// not the same as what `damage` made of the last picture.
fn check(p: &mut Picture, ctx: &egui::Context, eframe: &egui_glow::Painter, damage: &[Px]) {
    let [w, h] = p.size;
    let all = Px {
        left: 0,
        top: 0,
        right: w as i32,
        bottom: h as i32,
    };
    let is = eframe.read_screen_rgba([w, h]);
    p.draw(ctx, eframe, all);
    let should = eframe.read_screen_rgba([w, h]);
    let wrong = (is.pixels().iter().zip(should.pixels()).enumerate())
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| ((i % w as usize) as i32, (i / w as usize) as i32))
        .map(|(x, y)| Px {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        });
    let (n, place) = wrong.fold((0, None), |(n, at): (u32, Option<Px>), px| {
        (n + 1, Some(at.map_or(px, |at| at.join(px))))
    });
    match place {
        Some(place) => eprintln!("repaint: {n} pixels are wrong in {place:?}, drew {damage:?}"),
        None => eprintln!("repaint: right, drew {} places", damage.len()),
    }
}

/// eframe's own (`App::clear_color`).
fn clear_color() -> [f32; 4] {
    egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
}

/// Whether colours are dithered: they are not. Nothing in the window is a
/// long gradient, and it takes a computer without a graphics card longer.
pub const DITHERING: bool = false;

/// The graphics device was lost, and the picture with it (crate::textures).
/// It is made again as a whole.
pub fn forget() {
    // (its painter stays as it is: OpenGL has thrown away what it had)
    PICTURE.with_borrow_mut(|picture| *picture = None);
}

/// Before eframe draws a frame by itself, over `background`: it draws to the
/// window, which it could not clear.
fn by_itself(gl: &glow::Context, background: [f32; 4]) {
    PICTURE.with_borrow_mut(|picture| {
        let Some(p) = picture else { return };
        if p.kept == Kept::Window {
            // SAFETY: the context is current while a frame is painted
            unsafe {
                gl.draw_buffer(glow::BACK);
                gl.disable(glow::SCISSOR_TEST);
                let [r, g, b, a] = background;
                gl.clear_color(r, g, b, a);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            // drawn over, or lost as OpenGL went to another window
            p.shapes.clear();
        }
    });
}

fn paint(
    ctx: &egui::Context,
    kept: Kept,
    shapes: Vec<ClippedShape>,
    changed: &Changed,
    info: &egui::PaintCallbackInfo,
    eframe: &egui_glow::Painter,
) {
    let gl = eframe.gl();
    PICTURE.with_borrow_mut(|picture| {
        if picture.is_none() {
            match Picture::new(gl, kept) {
                Ok(p) => *picture = Some(std::mem::ManuallyDrop::new(p)),
                Err(e) => {
                    eprintln!("NotepadEX: the window can't be drawn: {e}");
                    return;
                }
            }
        }
        let Some(p) = picture else { return };
        p.begin(gl, kept, info.screen_size_px);
        let (damage, shapes) = p.compare(shapes, info.pixels_per_point, changed);
        p.shapes = shapes;
        for place in &damage {
            p.draw(ctx, eframe, *place);
        }
        if CHECK.load(Ordering::Relaxed) {
            check(p, ctx, eframe, &damage);
        }
        p.end(gl);
    });
}

pub struct Repaint {
    kept: Kept,
    viewport: ViewportId,
    changed: Arc<Mutex<Changed>>,
}

/// The plugin that does it, where OpenGL can.
pub fn prepare(cc: &eframe::CreationContext<'_>) -> Option<Repaint> {
    let gl = cc.gl.as_ref()?;
    // Development hook: NOTEPADEX_REPAINT=all is the usual way of eframe, to
    // compare with, =copy the way with a graphics card, and =check looks
    // whether each picture is right
    let way = std::env::var("NOTEPADEX_REPAINT").unwrap_or_default();
    if gl.version().major < 3 || way == "all" {
        return None;
    }
    CHECK.store(way == "check", Ordering::Relaxed);
    let kept = if way != "copy" && window_keeps(cc, gl) {
        Kept::Window
    } else {
        Kept::Copy
    };
    Some(Repaint {
        kept,
        viewport: ViewportId::ROOT,
        changed: Arc::default(),
    })
}

/// Whether what was drawn in a window is still there for the next frame.
#[cfg(target_os = "linux")]
fn window_keeps(cc: &eframe::CreationContext<'_>, gl: &glow::Context) -> bool {
    use raw_window_handle::{HasDisplayHandle as _, RawDisplayHandle as Display};

    // SAFETY: the context is current while the program is set up
    let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
    let x11 = cc
        .display_handle()
        .is_ok_and(|d| matches!(d.as_raw(), Display::Xlib(_) | Display::Xcb(_)));
    x11 && !gl.version().is_embedded && renderer.starts_with("llvmpipe")
}

#[cfg(not(target_os = "linux"))]
fn window_keeps(_: &eframe::CreationContext<'_>, _: &glow::Context) -> bool {
    false
}

/// A shape that draws the way `f` does.
fn callback(
    f: impl Fn(egui::PaintCallbackInfo, &egui_glow::Painter) + Send + Sync + 'static,
) -> ClippedShape {
    // of any size: what it draws has its own place
    let place = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1.0, 1.0));
    ClippedShape {
        clip_rect: place,
        shape: Shape::Callback(PaintCallback {
            rect: place,
            callback: Arc::new(egui_glow::CallbackFn::new(f)),
        }),
        transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
    }
}

impl egui::Plugin for Repaint {
    fn debug_name(&self) -> &'static str {
        "notepadex repaint"
    }

    // right before the output of the same window
    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        self.viewport = ui.ctx().viewport_id();
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        // textures are shared by all windows; the frame may never be painted
        if let Ok(mut changed) = self.changed.lock() {
            for (id, deltas) in &output.textures_delta.set {
                if *id != TextureId::default() {
                    changed.ids.insert(*id);
                } else if deltas.iter().any(|d| d.pos.is_none()) {
                    // new letters are only added, unless the texture grows
                    changed.all = true;
                }
            }
        }
        let root = self.viewport == ViewportId::ROOT;
        if !root || output.shapes.iter().any(|s| draws_itself(&s.shape)) {
            if self.kept == Kept::Window {
                let background = if root { clear_color() } else { [0.0; 4] };
                let first = callback(move |_, painter| by_itself(painter.gl(), background));
                output.shapes.insert(0, first);
            }
            return;
        }
        let shapes = Mutex::new(Some(flat(std::mem::take(&mut output.shapes))));
        let changed = self.changed.clone();
        let kept = if output.viewport_output.len() > 1 {
            Kept::Copy
        } else {
            self.kept
        };
        let ctx = ctx.clone();
        output.shapes.push(callback(move |info, painter| {
            let shapes = shapes.lock().ok().and_then(|mut s| s.take());
            let changed = changed.lock().map(|mut c| std::mem::take(&mut *c));
            if let (Some(shapes), Ok(changed)) = (shapes, changed) {
                paint(&ctx, kept, shapes, &changed, &info, painter);
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{CornerRadius, Mesh, RectShape, Vertex};
    use egui::{vec2, Color32};

    fn shape(shape: Shape) -> ClippedShape {
        ClippedShape {
            clip_rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 500.0)),
            shape,
            transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
        }
    }

    fn px(left: i32, top: i32, right: i32, bottom: i32) -> Px {
        Px {
            left,
            top,
            right,
            bottom,
        }
    }

    fn pairs(old: &str, new: &str) -> String {
        let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        pair(&old, &new, |a, b| a == b)
            .iter()
            .map(|p| p.map_or('-', |i| old[i]))
            .collect()
    }

    #[test]
    fn frames_are_the_same_again_after_a_change() {
        assert_eq!(pairs("abcdef", "abcdef"), "abcdef");
        // one is another
        assert_eq!(pairs("abcdef", "abXdef"), "ab-def");
        // more, fewer
        assert_eq!(pairs("abcdef", "abXYcdef"), "ab--cdef");
        assert_eq!(pairs("abcdef", "abef"), "abef");
        // at the ends
        assert_eq!(pairs("abc", "Xabc"), "-abc");
        assert_eq!(pairs("abc", "abcX"), "abc-");
        assert_eq!(pairs("", "ab"), "--");
        // one that comes again elsewhere is not where the rest goes on
        assert_eq!(pairs("abcdef", "abfcdef"), "ab-cdef");
        // another window altogether
        assert_eq!(pairs("abcdefgh", "ABCDEFGH"), "--------");
    }

    #[test]
    fn pairs_never_cross() {
        let old: Vec<u32> = (0..300).map(|n| n * 7 % 13).collect();
        for cut in [0, 1, 50, 299] {
            let mut new = old.clone();
            new.remove(cut);
            new.insert(cut / 2, 99);
            let found: Vec<usize> = pair(&old, &new, |a, b| a == b)
                .into_iter()
                .flatten()
                .collect();
            assert!(found.windows(2).all(|w| w[0] < w[1]), "{cut}");
        }
    }

    #[test]
    fn near_rectangles_are_drawn_as_one() {
        let far = vec![px(0, 0, 100, 20), px(400, 400, 500, 420)];
        assert_eq!(joined(far.clone()), far);
        let near = vec![px(0, 0, 100, 20), px(90, 0, 200, 20), Px::NONE];
        assert_eq!(joined(near), [px(0, 0, 200, 20)]);
        let many = (0..40).map(|n| px(n * 50, n * 50, n * 50 + 40, n * 50 + 40));
        let all: Vec<Px> = many.collect();
        let drawn = joined(all.clone());
        assert!(drawn.len() <= RECTS);
        for r in all {
            assert!(drawn.iter().any(|d| d.join(r) == *d), "{r:?} is left out");
        }
        // the lines of a text that scrolled, and something far from them
        let lines = (0..300).map(|n| px(50, n * 20, 400 + n % 7, n * 20 + 16));
        let all: Vec<Px> = lines.chain([px(2000, 0, 2010, 10)]).collect();
        let drawn = joined(all);
        assert_eq!(drawn, [px(50, 0, 406, 5996), px(2000, 0, 2010, 10)]);
    }

    fn bars(widths: &[f32]) -> Shape {
        let mut mesh = Mesh::default();
        for (n, w) in widths.iter().enumerate() {
            let at = pos2(10.0, 10.0 * n as f32);
            mesh.add_colored_rect(Rect::from_min_size(at, vec2(*w, 5.0)), Color32::RED);
        }
        Shape::mesh(mesh)
    }

    #[test]
    fn a_line_of_the_minimap_is_a_small_change() {
        let old = shape(bars(&[50.0, 60.0, 70.0, 80.0]));
        let around = |new: Shape| mesh_change(&old, &shape(new), 1.0);
        // the second bar is longer
        assert_eq!(
            around(bars(&[50.0, 90.0, 70.0, 80.0])),
            Some(vec![px(8, 8, 102, 17)])
        );
        // one more at the end
        assert_eq!(
            around(bars(&[50.0, 60.0, 70.0, 80.0, 20.0])),
            Some(vec![px(8, 38, 32, 47)])
        );
        // fewer: where it was
        assert_eq!(
            around(bars(&[50.0, 60.0, 70.0])),
            Some(vec![px(8, 28, 92, 37)])
        );
        assert_eq!(around(bars(&[50.0, 60.0, 70.0, 80.0])), Some(vec![]));
        // another picture, or not a mesh
        let mut other = Mesh::with_texture(TextureId::User(1));
        other.vertices.push(Vertex::default());
        assert_eq!(around(Shape::mesh(other)), None);
        assert_eq!(around(Shape::Noop), None);
    }

    #[test]
    fn sparks_far_from_each_other_are_several_places() {
        let sparks = |places: &[(f32, f32)]| {
            let mut mesh = Mesh::default();
            for (x, y) in places {
                let r = Rect::from_min_size(pos2(*x, *y), vec2(4.0, 4.0));
                mesh.add_colored_rect(r, Color32::RED);
            }
            shape(Shape::mesh(mesh))
        };
        let old = sparks(&[(100.0, 100.0), (400.0, 300.0)]);
        let new = sparks(&[(102.0, 101.0), (406.0, 303.0)]);
        let mut places = mesh_change(&old, &new, 1.0).unwrap();
        places.sort_by_key(|r| r.left);
        assert_eq!(
            places,
            [px(98, 98, 108, 107), px(398, 298, 412, 309)],
            "where they were and are"
        );
    }

    #[test]
    fn shapes_are_marked_inside_their_clip_rectangle() {
        let at = Rect::from_min_max(pos2(10.0, 10.0), pos2(20.0, 600.0));
        let s = shape(Shape::Rect(RectShape::filled(
            at,
            CornerRadius::ZERO,
            Color32::RED,
        )));
        assert_eq!(bounds(&s, 1.0), px(8, 8, 22, 500));
        assert_eq!(bounds(&s, 2.0), px(18, 18, 42, 1000));
        assert_eq!(bounds(&shape(Shape::Vec(Vec::new())), 1.0), Px::NONE);
    }

    #[test]
    fn groups_are_taken_apart_in_order() {
        let line = |x: f32| Shape::hline(x..=x + 1.0, x, (1.0, Color32::RED));
        let group = Shape::Vec(vec![line(1.0), Shape::Noop, Shape::Vec(vec![line(2.0)])]);
        let all = flat(vec![shape(group), shape(line(3.0))]);
        let shapes: Vec<Shape> = all.into_iter().map(|s| s.shape).collect();
        assert_eq!(shapes, [line(1.0), line(2.0), line(3.0)]);
    }
}
