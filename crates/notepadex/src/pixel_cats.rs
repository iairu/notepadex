//! Plugins > Pixel Cats, NotepadEX's own: three small cats at the bottom
//! of the editor that run about, and after the mouse pointer when it moves.
//!
//! - *Tiny Chasers*: black and white cats in the lowest fifth of the editor.
//! - *Cherry Blossom Scene*: Japanese cats in front of a gate, a mountain and
//!   a cherry tree, which are see-through and behind the text.
//!
//! They are at the bottom of what is seen of the text, wherever it is scrolled
//! to, and keep out of its way: they run to where the rows beside them have no
//! text ([`gap`]). Where the text leaves no room they are in front of it. Only
//! the scenery is behind it. They take no clicks and no keys.
//!
//! They cost nothing while they are off. On, all they show is one small
//! texture, and they ask for a frame every [`STEP`] seconds while one of them
//! runs and for none while all of them sit. While someone types they ask for
//! none either, and take their steps in the frames that the keys make. They
//! sleep, and nothing is drawn for them, while another window is in front and
//! when nobody touched the mouse or the keys for [`AWAY`] seconds.
//! ([`crate::frame_rate`] draws the window at a steady rate while they are on,
//! if the user does not want it otherwise. What they ask for is for then.)
//!
//! Turning them on is asking for something that moves, so they run although
//! animations are off in Preferences > MISC. at first, and also when Windows
//! has its animation effects off. *Let Them Run* is what keeps them still.
//!
//! With *Change Less Often* every rest and nap is [`CALM`] times as long, and
//! a cat that rests does not get up for the pointer.

use egui::emath::GuiRounding;
use egui::epaint::{Shape, TextureId};
use egui::{pos2, vec2, Color32, ColorImage, Context, Event, Painter, Rect, TextureHandle};

pub const TITLE: &str = "Pixel Cats";
pub const ID_CALM: i32 = 22054;
pub const ID_OFF: i32 = 22055;
pub const ID_CHASERS: i32 = 22056;
pub const ID_BLOSSOM: i32 = 22057;
pub const ID_RUN: i32 = 22058;
pub const ID_ABOUT: i32 = 22059;

/// The Plugins > Pixel Cats submenu: (id, title); "-" is a separator.
pub const MENU: &[(i32, &str)] = &[
    (ID_OFF, "Off"),
    (ID_CHASERS, "Tiny Chasers"),
    (ID_BLOSSOM, "Cherry Blossom Scene"),
    (0, "-"),
    (ID_RUN, "Let Them Run"),
    (ID_CALM, "Change Less Often"),
    (0, "-"),
    (ID_ABOUT, "About"),
];

/// Seconds between two steps of a running cat.
const STEP: f64 = 0.1;
/// Seconds after a key in which the cats ask for no frame.
const TYPED: f64 = 0.5;
/// Seconds after the pointer moved in which they run to it, and not about.
const CHASE: f64 = 3.0;
/// Seconds without the mouse and the keys after which they sleep.
pub const AWAY: f64 = if cfg!(test) { 20.0 } else { 300.0 };
/// Seconds of a nap, which one out of [`NAPS`] rests is.
const NAP: f64 = 8.0;
const NAPS: u32 = 12;
/// How many times as long they rest with *Change Less Often*.
const CALM: f64 = 8.0;
/// The part of the editor's height that is the cats'.
const SHARE: f32 = 0.2;
/// Free room between a cat and the text, in points.
const ROOM: f32 = 8.0;
/// How opaque the scene behind the text is, of 255.
const FAINT: u8 = 110;
const PETALS: u32 = 22;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Off,
    Chasers,
    Blossom,
}

/// What is set in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub look: Look,
    pub run: bool,
    /// They rest longer, also when the pointer moves.
    pub calm: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            look: Look::Off,
            run: true,
            calm: false,
        }
    }
}

/// The looks by their names in settings.json, in the order of their numbers.
pub const LOOKS: &[&str] = &["off", "chasers", "blossom"];

impl Look {
    /// The number it is stored as.
    pub fn number(self) -> usize {
        self as usize
    }

    pub fn read(number: &str) -> Look {
        match number.trim() {
            "1" => Look::Chasers,
            "2" => Look::Blossom,
            _ => Look::Off,
        }
    }
}

pub fn checked(o: Options, id: i32) -> bool {
    match id {
        ID_OFF => o.look == Look::Off,
        ID_CHASERS => o.look == Look::Chasers,
        ID_BLOSSOM => o.look == Look::Blossom,
        ID_RUN => o.run,
        ID_CALM => o.calm,
        _ => false,
    }
}

/// The commands of the submenu. False for any other command.
pub fn run(app: &mut crate::app::App, id: i32) -> bool {
    let o = &mut app.settings.cats;
    match id {
        ID_OFF => o.look = Look::Off,
        ID_CHASERS => o.look = Look::Chasers,
        ID_BLOSSOM => o.look = Look::Blossom,
        ID_RUN => o.run = !o.run,
        ID_CALM => o.calm = !o.calm,
        ID_ABOUT => app.dialogs.message(
            TITLE,
            "Pixel Cats for NotepadEX\nThree cats that run about at the bottom of the \
             editor and after the mouse pointer, beside the text where there is room.",
        ),
        _ => return false,
    }
    true
}

// ----- the pictures ---------------------------------------------------------

/// The poses of a cat that looks to the right. Every character is a pixel:
/// see [`Coat::colour`].
struct Poses {
    stretched: &'static str,
    gathered: &'static str,
    sitting: &'static str,
    asleep: &'static str,
}

const TINY: Poses = Poses {
    stretched: "
...........o.o.
o..........ooo.
.o.oooooooooooo
..oooooooooxoxo
..ooooooooooooo
.ooooooooooooo.
oo.oo....ooo.oo
o.o........oo..",
    gathered: "
...........o.o.
...oooo....ooo.
o.oooooooooooo.
oooooooooooxoxo
..ooooooooooooo
..oooooooooooo.
...ooo.oooo....
....oo.oo......",
    sitting: "
.o...o...
.ooooo...
.oxoxo...
.ooooo...
..ooo....
.ooooo...
.ooooo.o.
.ooooooo.
.ooooo...",
    asleep: "
..ooooo..o.o.
.ooooooooooo.
ooooooooxxoxx
.oooooooooooo",
};

const LARGE: Poses = Poses {
    stretched: "
...................h....h..
...................hh..hh..
..................hhhhhhhh.
.tt...............hhhhHHHHH
tttt..bbbsbbsbBBBhhHHHHHHHH
.tttbbbbbsbbsbBBBBHHEHHHEHH
...bbbbbbsbbsBBBBBHHEHHHEHH
...bbbbbbbbbBBBBBBHPHHNHHPH
..LBbbbbbbBBBBBBBBcHWWWWWH.
.LLLBBBBBBBWWWBBBBBcccgc...
LLLLBBB.......BBBBLLL......
LLL..............LLLLLL....
WW..................LLWW...",
    gathered: "
...................h....h..
...................hh..hh..
..................hhhhhhhh.
.....bbbsbbsb.....hhhhHHHHH
tt.bbbbbsbbsbbBBBhhHHHHHHHH
ttbbbbbbsbbsbBBBBBHHEHHHEHH
tttbbbbbbbbBBBBBBBHHEHHHEHH
..bbbbbbbbBBBBBBBBHPHHNHHPH
..BBbbbbbBBBBBBBBBcHWWWWWH.
..BBBBBBBWWWBBBBBBBcccgc...
...LLLBBB...BBLLLBB........
.....LLLLL.LLLLLL..........
.......LWW.WWL.............",
    sitting: "
..h.......h..
..hh.....hh..
..hihhhhhih..
.hhhhhhHHHHH.
.hhhhhHHHHHH.
.hhEhhHHHEHH.
.hhEhhHHHEHH.
.HPHHWNWHHPH.
..HHWWWWWHH..
...cccgccc...
..bbBWWWBBB..
.bbBBWWWBBBB.
.bbBBWWWBBBB.
.bbBBWWWBBBBt
.BBBLLWLLBBtt
..BBWWWWWBBt.",
    asleep: "
...................
...bbbbbbb.........
..bbbsbbsbbb.h...h.
.bbbbsbbsbBBhhhhhhh
.bbbbbbbbBBhhhhHHHH
tbbbbbbBBBBhEEhHEEH
ttttBBBBBBBHPHWNHPH
.ttttttttWWWWWWWWH.",
};

type Rgb = [u8; 3];

/// The colours of a cat.
struct Coat {
    body: Rgb,
    back: Rgb,
    stripe: Rgb,
    tail: Rgb,
    white: Rgb,
    eye: Rgb,
    collar: Rgb,
    outline: Rgb,
}

/// The three coats: white with patches, brown tabby and white.
const COATS: [Coat; 3] = [
    Coat {
        body: [255, 246, 230],
        back: [238, 148, 64],
        stripe: [59, 50, 56],
        tail: [59, 50, 56],
        white: [255, 250, 240],
        eye: [42, 42, 53],
        collar: [216, 50, 60],
        outline: [58, 42, 42],
    },
    Coat {
        body: [169, 138, 104],
        back: [139, 109, 77],
        stripe: [84, 64, 46],
        tail: [139, 109, 77],
        white: [255, 250, 240],
        eye: [42, 42, 53],
        collar: [63, 157, 92],
        outline: [58, 42, 42],
    },
    Coat {
        body: [255, 255, 255],
        back: [255, 255, 255],
        stripe: [255, 255, 255],
        tail: [255, 255, 255],
        white: [255, 250, 240],
        eye: [59, 131, 199],
        collar: [216, 50, 60],
        outline: [91, 85, 96],
    },
];

const INK: Coat = Coat {
    body: [255, 255, 255],
    back: [255, 255, 255],
    stripe: [255, 255, 255],
    tail: [255, 255, 255],
    white: [255, 255, 255],
    eye: [17, 17, 17],
    collar: [17, 17, 17],
    outline: [17, 17, 17],
};

impl Coat {
    fn colour(&self, c: u8) -> Rgb {
        match c {
            b'b' | b'h' => self.back,
            b's' => self.stripe,
            b't' => self.tail,
            b'W' => self.white,
            b'E' | b'x' => self.eye,
            b'c' => self.collar,
            b'g' => [255, 210, 63],
            b'N' => [232, 122, 134],
            b'P' | b'i' => [247, 179, 174],
            // B, H, L: body, head and legs, and o of the tiny ones
            _ => self.body,
        }
    }
}

/// A picture made of pixels, clear at first.
struct Canvas {
    size: [usize; 2],
    px: Vec<Color32>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Canvas {
        Canvas {
            size: [w, h],
            px: vec![Color32::TRANSPARENT; w * h],
        }
    }

    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, [r, g, b]: Rgb) {
        for y in y.max(0)..(y + h).min(self.size[1] as i32) {
            for x in x.max(0)..(x + w).min(self.size[0] as i32) {
                self.px[y as usize * self.size[0] + x as usize] = Color32::from_rgb(r, g, b);
            }
        }
    }
}

/// How large a pose is with its outline.
fn pose_size(rows: &str) -> [usize; 2] {
    let rows = rows.trim_start().lines();
    let w = rows.clone().map(str::len).max().unwrap_or(0);
    [w + 2, rows.count() + 2]
}

/// Draws a pose with an outline around it at `at`.
fn pose(canvas: &mut Canvas, at: [i32; 2], rows: &str, coat: &Coat, shaded: bool) {
    let rows: Vec<&[u8]> = rows.trim_start().lines().map(str::as_bytes).collect();
    let [w, h] = pose_size(std::str::from_utf8(&rows.join(&b'\n')).unwrap_or_default());
    let pixel = |x: i32, y: i32| {
        let row = usize::try_from(y).ok().and_then(|y| rows.get(y))?;
        let c = usize::try_from(x).ok().and_then(|x| row.get(x))?;
        (*c != b'.').then_some(*c)
    };
    for y in -1..h as i32 - 1 {
        for x in -1..w as i32 - 1 {
            let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)];
            let colour = match pixel(x, y) {
                Some(c) => {
                    let colour = coat.colour(c);
                    let fur = b"BbHhLWts".contains(&c);
                    // darker at the lower edge
                    if shaded && fur && pixel(x, y + 1).is_none() {
                        colour.map(|v| (u16::from(v) * 84 / 100) as u8)
                    } else {
                        colour
                    }
                }
                None if beside.iter().any(|(a, b)| pixel(x + a, y + b).is_some()) => coat.outline,
                None => continue,
            };
            canvas.fill(at[0] + x + 1, at[1] + y + 1, 1, 1, colour);
        }
    }
}

/// The scene, and its row of grass at the bottom.
const SCENE: [usize; 2] = [206, 62];
const GRASS: usize = 4;

/// Numbers that look random and are the same every time.
fn mixed(n: u32) -> u32 {
    let n = (n ^ (n >> 16)).wrapping_mul(0x45d9_f3b5);
    let n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n ^ (n >> 14)
}

fn scene(c: &mut Canvas) {
    let ground = (SCENE[1] - GRASS) as i32;
    // the mountain and its snow
    for i in 0..30 {
        let w = 8 + i * 4;
        let snow = i < 8 || (i < 11 && i % 2 == 1);
        let colour = if snow {
            [255, 255, 255]
        } else {
            [150, 172, 216]
        };
        c.fill(108 - w / 2, ground - 30 + i, w, 1, colour);
    }
    // the gate
    let (red, dark) = ([216, 67, 47], [74, 58, 68]);
    c.fill(1, ground - 28, 38, 2, dark);
    c.fill(3, ground - 26, 34, 3, red);
    c.fill(6, ground - 20, 28, 2, red);
    c.fill(8, ground - 24, 3, 24, red);
    c.fill(29, ground - 24, 3, 24, red);
    // the cherry tree
    let wood = [122, 85, 72];
    c.fill(170, ground - 24, 4, 24, wood);
    c.fill(165, ground - 26, 6, 3, wood);
    c.fill(173, ground - 28, 7, 3, wood);
    let pinks = [[255, 196, 214], [255, 176, 200], [255, 217, 228]];
    for (n, (x, y, r)) in [(162, -32, 11), (174, -38, 14), (187, -31, 11)]
        .into_iter()
        .enumerate()
    {
        for b in -r..=r {
            for a in -r..=r {
                let seed = mixed((n as u32) << 16 | ((a + 32) as u32) << 8 | (b + 32) as u32);
                if a * a + b * b <= r * r + 4 - (seed % 18) as i32 {
                    let pink = pinks[(seed >> 8) as usize % pinks.len()];
                    c.fill(x + a, ground + y + b, 1, 1, pink);
                }
            }
        }
    }
    c.fill(0, ground, SCENE[0] as i32, GRASS as i32, [169, 208, 142]);
    c.fill(0, ground, SCENE[0] as i32, 1, [134, 184, 107]);
}

/// A part of the texture, in pixels.
type Part = [usize; 4];

/// The one texture of a look.
#[derive(Clone)]
struct Sheet {
    texture: TextureHandle,
    size: [usize; 2],
    /// Of each cat: stretched, gathered, sitting, asleep.
    cats: [[Part; 4]; 3],
    /// The scene, a column of its grass, and a petal.
    scene: Option<[Part; 3]>,
}

fn draw(look: Look) -> (Canvas, [[Part; 4]; 3], Option<[Part; 3]>) {
    let blossom = look == Look::Blossom;
    let poses = if blossom { &LARGE } else { &TINY };
    let poses = [poses.stretched, poses.gathered, poses.sitting, poses.asleep];
    let sizes = poses.map(pose_size);
    let high = sizes.iter().map(|s| s[1]).max().unwrap_or(0) + 1;
    let wide = sizes.iter().map(|s| s[0] + 1).sum::<usize>();
    let top = 3 * high;
    let mut canvas = if blossom {
        Canvas::new(wide.max(SCENE[0]), top + SCENE[1] + 2)
    } else {
        Canvas::new(wide, top)
    };
    let mut cats = [[[0; 4]; 4]; 3];
    for (n, cat) in cats.iter_mut().enumerate() {
        let coat = if blossom { &COATS[n] } else { &INK };
        let mut x = 0;
        for (i, rows) in poses.iter().enumerate() {
            pose(
                &mut canvas,
                [x as i32, (n * high) as i32],
                rows,
                coat,
                blossom,
            );
            cat[i] = [x, n * high, sizes[i][0], sizes[i][1]];
            x += sizes[i][0] + 1;
        }
    }
    let parts = blossom.then(|| {
        let mut picture = Canvas::new(SCENE[0], SCENE[1]);
        scene(&mut picture);
        for (y, row) in picture.px.chunks(SCENE[0]).enumerate() {
            let at = (top + y) * canvas.size[0];
            canvas.px[at..at + row.len()].copy_from_slice(row);
        }
        canvas.fill(0, (top + SCENE[1] + 1) as i32, 2, 1, [255, 157, 187]);
        [
            [0, top, SCENE[0], SCENE[1]],
            [0, top + SCENE[1] - GRASS, 1, GRASS],
            [0, top + SCENE[1] + 1, 2, 1],
        ]
    });
    (canvas, cats, parts)
}

impl Sheet {
    fn new(ctx: &Context, look: Look) -> Sheet {
        let (canvas, cats, scene) = draw(look);
        let image = ColorImage::new(canvas.size, canvas.px);
        Sheet {
            texture: crate::textures::kept(ctx, "pixel cats", image, egui::TextureOptions::NEAREST),
            size: canvas.size,
            cats,
            scene,
        }
    }

    fn uv(&self, [x, y, w, h]: Part) -> Rect {
        let at = |x: usize, y: usize| {
            pos2(
                x as f32 / self.size[0] as f32,
                y as f32 / self.size[1] as f32,
            )
        };
        Rect::from_min_max(at(x, y), at(x + w, y + h))
    }
}

// ----- the cats -------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cat {
    /// The middle, in points from the left of the editor's text.
    x: f32,
    /// Whether it has a place yet.
    there: bool,
    left: bool,
    running: bool,
    /// Where it runs to by itself, from 0 to 1 of the room it has; none: to
    /// the pointer.
    aim: Option<f32>,
    /// Until when it rests, and whether it sleeps then.
    rests: f64,
    nap: bool,
    /// It rests until then whatever the pointer does.
    held: bool,
    #[cfg(test)]
    shown: Rect,
}

impl Default for Cat {
    fn default() -> Cat {
        Cat {
            x: 0.0,
            there: false,
            left: false,
            running: false,
            aim: None,
            rests: 0.0,
            nap: false,
            held: false,
            #[cfg(test)]
            shown: Rect::NOTHING,
        }
    }
}

/// The cats of an editor.
#[derive(Clone)]
pub struct State {
    look: Look,
    sheet: Sheet,
    cats: [Cat; 3],
    /// Where they run to, from the left of the text.
    goal: f32,
    pointer: Option<egui::Pos2>,
    /// When the last step was, and how many there were.
    stepped: f64,
    steps: u32,
    typed: f64,
    /// When the pointer moved over the text, and when there was any input.
    moved: f64,
    used: f64,
    /// Seconds until the next frame they need; none while they sleep.
    wants: Option<f64>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("State")
            .field("look", &self.look)
            .field("cats", &self.cats)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
impl State {
    pub fn places(&self) -> [f32; 3] {
        self.cats.map(|c| c.x)
    }

    pub fn running(&self) -> [bool; 3] {
        self.cats.map(|c| c.running)
    }

    /// Where they were drawn last.
    pub fn shown(&self) -> [Rect; 3] {
        self.cats.map(|c| c.shown)
    }

    pub fn wants(&self) -> Option<f64> {
        self.wants
    }
}

/// Where they are drawn in this frame.
pub struct Stage {
    texture: TextureId,
    /// The text area of the editor, without margins and scroll bars.
    area: Rect,
    /// Points of a pixel of the pictures.
    pixel: f32,
    steps: u32,
    scene: Option<[Rect; 3]>,
}

/// Before the text: the stage, when there are cats in this editor.
pub fn stage(
    state: &mut Option<Box<State>>,
    ctx: &Context,
    look: Look,
    area: Rect,
) -> Option<Stage> {
    if look == Look::Off {
        *state = None;
        return None;
    }
    if area.width() < 100.0 || area.height() < 160.0 {
        return None;
    }
    let state = match state {
        Some(s) if s.look == look => s,
        _ => {
            let now = ctx.input(|i| i.time);
            let from = area.width() * 0.8;
            state.insert(Box::new(State {
                look,
                sheet: Sheet::new(ctx, look),
                cats: Default::default(),
                goal: from,
                pointer: None,
                stepped: now,
                steps: 0,
                typed: f64::NEG_INFINITY,
                moved: f64::NEG_INFINITY,
                used: now,
                wants: None,
            }))
        }
    };
    // whole pixels of the screen: every pixel of a cat is as large
    let ppp = ctx.pixels_per_point();
    let large = look == Look::Blossom && area.width() >= 640.0 && area.height() >= 450.0;
    let pixel = ((if large { 3.0 } else { 2.0 }) * ppp).round().max(1.0) / ppp;
    Some(Stage {
        texture: state.sheet.texture.id(),
        area: area.round_to_pixels(ppp),
        pixel,
        steps: state.steps,
        scene: state.sheet.scene.map(|p| p.map(|p| state.sheet.uv(p))),
    })
}

impl Stage {
    /// The scene behind the text, as far as it is within `clip`: after a
    /// background, and before its text.
    pub fn paint(&self, painter: &Painter, clip: Rect) {
        let Some([scene, grass, petal]) = self.scene else {
            return;
        };
        let size = vec2(SCENE[0] as f32, SCENE[1] as f32) * self.pixel;
        if clip.bottom() <= self.area.bottom() - size.y * 1.5 {
            return;
        }
        let clip = painter.clip_rect().intersect(clip).intersect(self.area);
        let painter = painter.with_clip_rect(clip);
        let tint = Color32::from_white_alpha(FAINT);
        let corner = self.area.right_bottom();
        let picture = Rect::from_min_max(corner - size, corner);
        let ground = Rect::from_min_max(
            pos2(self.area.left(), corner.y - GRASS as f32 * self.pixel),
            pos2(picture.left(), corner.y),
        );
        if ground.is_positive() {
            painter.image(self.texture, ground, grass, tint);
        }
        painter.image(self.texture, picture, scene, tint);
        // the petals fall, and drift to the left
        let (wide, high) = (SCENE[0] as u32, SCENE[1] as u32 * 3 / 2 - GRASS as u32);
        for n in 0..PETALS {
            let seed = mixed(n + 1);
            let fallen = self.steps / (1 + n % 2) + seed % high;
            let (y, round) = (fallen % high, fallen / high);
            let x = (mixed(seed ^ round) + wide * 8 - fallen % (wide * 8) / 2) % wide;
            let at = pos2(
                picture.left() + x as f32 * self.pixel,
                corner.y - (high - y + GRASS as u32) as f32 * self.pixel,
            );
            let r = Rect::from_min_size(at, vec2(2.0, 1.0) * self.pixel);
            painter.image(self.texture, r, petal, tint);
        }
    }
}

/// The widest part of `from..to` that none of `taken` is in, with room
/// beside it.
fn gap(from: f32, to: f32, taken: &mut [(f32, f32)]) -> (f32, f32) {
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best = (from, from);
    let mut at = from;
    for &(a, b) in taken.iter() {
        let end = (a - ROOM).min(to);
        if end - at > best.1 - best.0 {
            best = (at, end);
        }
        at = at.max(b + ROOM);
    }
    if to - at > best.1 - best.0 {
        best = (at, to);
    }
    best
}

/// Where the text and the pictures of this frame are that reach below
/// `top`: the shapes drawn since the one numbered `first`.
fn text_below(painter: &Painter, first: usize, top: f32, not: &[TextureId]) -> Vec<Rect> {
    painter.ctx().graphics(|g| {
        let Some(list) = g.get(painter.layer_id()) else {
            return Vec::new();
        };
        list.all_entries()
            .skip(first)
            .filter(|s| match &s.shape {
                Shape::Text(_) | Shape::Vec(_) => true,
                Shape::Rect(r) => r
                    .brush
                    .as_ref()
                    .is_some_and(|b| !not.contains(&b.fill_texture_id)),
                _ => false,
            })
            .map(|s| s.shape.visual_bounding_rect().intersect(s.clip_rect))
            .filter(|r| r.is_positive() && r.bottom() > top)
            .collect()
    })
}

/// After the text: moves the cats and draws them in front of it. `first` is
/// the number of the text's first shape, and `behind` the picture behind it.
pub fn show(
    state: &mut State,
    stage: &Stage,
    painter: &Painter,
    options: Options,
    first: usize,
    behind: Option<TextureId>,
) {
    let (may_run, calm) = (options.run, options.calm);
    let ctx = painter.ctx().clone();
    let area = stage.area;
    let (now, pointer, key, input, focused) = ctx.input(|i| {
        let key = |e: &Event| matches!(e, Event::Key { .. } | Event::Text(_) | Event::Ime(_));
        (
            i.time,
            i.pointer.latest_pos(),
            i.events.iter().any(key),
            !i.events.is_empty(),
            i.focused,
        )
    });
    if key {
        state.typed = now;
    }
    if input {
        state.used = now;
    }
    if focused && pointer != state.pointer {
        state.pointer = pointer;
        if let Some(p) = pointer.filter(|p| may_run && area.contains(*p)) {
            state.goal = p.x - area.left();
            state.moved = now;
        }
    }
    let awake = focused && now - state.used < AWAY;
    let chase = now - state.moved < CHASE;

    let sizes = state.sheet.cats[0].map(|[_, _, w, h]| vec2(w as f32, h as f32) * stage.pixel);
    let wide = sizes.iter().fold(0.0f32, |w, s| w.max(s.x));
    let high = sizes.iter().fold(0.0f32, |h, s| h.max(s.y));
    let strip = (area.height() * SHARE).max(high);
    let not = [Some(stage.texture), behind].map(|t| t.unwrap_or(stage.texture));
    let text = text_below(painter, first, area.bottom() - strip, &not);

    // steps that were missed are not made up for: a cat never jumps ahead
    let due = now - state.stepped >= STEP;
    let typing = now - state.typed < TYPED;
    let step = due && may_run && awake;
    if due {
        state.stepped = now;
    }
    let mut any = false;
    let mut next = f64::INFINITY;
    for (n, cat) in state.cats.iter_mut().enumerate() {
        // the tiny ones each on a height of their own, the others on the
        // grass
        let up = match state.look {
            Look::Blossom => stage.pixel,
            _ => ((strip - high) * n as f32 / 2.0 / stage.pixel).floor() * stage.pixel,
        };
        let foot = area.bottom() - up;
        let mut taken: Vec<(f32, f32)> = text
            .iter()
            .filter(|r| r.top() < foot && r.bottom() > foot - high)
            .map(|r| (r.left() - area.left(), r.right() - area.left()))
            .collect();
        let place = wide + 2.0 * stage.pixel;
        // side by side beside the text; those without room anywhere
        let free = gap(0.0, area.width(), &mut taken);
        let room = free.1 - free.0 >= place * (n + 1) as f32;
        let (from, to) = if room { free } else { (0.0, area.width()) };
        let order = [1.0, 0.0, 2.0][n];
        let (low, top) = (from + wide / 2.0, to - wide / 2.0);
        let all = to - from >= place * 3.0;
        let (low, top) = if all {
            (low + order * place, top - (2.0 - order) * place)
        } else {
            (low + n as f32 * place, top)
        };
        let top = top.max(low);
        // one that rests stays where it is, as long as it is not in the text
        let stays = calm && may_run && cat.held && !cat.running && now < cat.rests;
        if stays {
            cat.aim = Some((cat.x.clamp(low, top) - low) / (top - low).max(1.0));
        } else if chase || !may_run {
            cat.aim = None;
        }
        let goal = match cat.aim {
            Some(part) => low + (top - low) * part,
            None => (state.goal + (order - 1.0) * place).clamp(low, top),
        };
        if !cat.there {
            (cat.x, cat.there) = (goal, true);
        }
        let covers = |x: f32| {
            let (left, right) = (x - wide / 2.0, x + wide / 2.0);
            taken.iter().any(|t| t.0 < right && t.1 > left)
        };
        let far = goal - cat.x;
        // the one in front is the fastest, so that none runs into another
        let ahead = if far < 0.0 { 2.0 - order } else { order };
        let speed = stage.pixel * (5.0 + ahead);
        // one that sits gets up only when it is worth it, or to leave the text
        let leave = cat.running || (room && covers(cat.x));
        let away = far.abs() > if leave { 0.5 } else { speed * 2.0 };
        if !may_run {
            cat.x = goal;
            cat.running = false;
        } else if step {
            cat.running = away;
            if cat.running {
                cat.left = far < 0.0;
                cat.x += far.clamp(-speed, speed);
                // it will sit for one to three seconds when it is there
                let luck = mixed(state.steps * 3 + n as u32);
                cat.held = calm;
                cat.nap = !chase && luck.is_multiple_of(NAPS);
                let sits = 1.0 + f64::from(luck >> 8 & 255) / 128.0;
                let rest = sits + if cat.nap { NAP } else { 0.0 };
                cat.rests = now + if calm { rest * CALM } else { rest };
            } else if !chase && now >= cat.rests {
                let part = (mixed(state.steps * 3 + n as u32 + 0x5000) >> 8 & 1023) as f32 / 1023.0;
                // to the other side when that is too near to be a run
                let near = (low + (top - low) * part - cat.x).abs() < (top - low) / 4.0;
                cat.aim = Some(if near { (part + 0.5) % 1.0 } else { part });
                cat.held = false;
                // where there is no room to run it tries again later
                cat.rests = now + 1.0;
                state.steps = state.steps.wrapping_add(1);
                any = true;
            }
        }
        if !calm {
            // it was turned off in the middle of a long rest
            cat.rests = cat.rests.min(now + 3.0 + NAP);
        }
        any |= cat.running || (may_run && away);
        next = next.min(cat.rests.max(state.moved + CHASE));
        let sleeping = may_run && (!awake || (cat.nap && !cat.running));
        let which = match (cat.running && awake, sleeping) {
            (true, _) => (state.steps as usize + n) % 2,
            (_, true) => 3,
            _ => 2,
        };
        let size = sizes[which];
        let snap = |v: f32| (v / stage.pixel).round() * stage.pixel;
        let at = pos2(area.left() + snap(cat.x - size.x / 2.0), foot - size.y);
        let mut uv = state.sheet.uv(state.sheet.cats[n][which]);
        if cat.left {
            std::mem::swap(&mut uv.min.x, &mut uv.max.x);
        }
        let rect = Rect::from_min_size(at, size).round_to_pixels(ctx.pixels_per_point());
        #[cfg(test)]
        {
            cat.shown = rect;
        }
        painter.image(stage.texture, rect, uv, Color32::WHITE);
    }
    if step && any {
        state.steps = state.steps.wrapping_add(1);
    }
    state.wants = if !awake || !may_run {
        None
    } else if typing {
        Some(state.typed + TYPED - now)
    } else if any {
        Some(STEP)
    } else {
        Some((next - now).max(STEP))
    };
    if let Some(wait) = state.wants {
        ctx.request_repaint_after_secs(wait.max(0.01) as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_widest_gap_beside_the_text() {
        let free = gap(0.0, 500.0, &mut [(0.0, 200.0), (20.0, 100.0)]);
        assert_eq!(free, (208.0, 500.0));
        // right-to-left text
        assert_eq!(gap(0.0, 500.0, &mut [(300.0, 500.0)]), (0.0, 292.0));
        assert_eq!(gap(0.0, 500.0, &mut []), (0.0, 500.0));
        let (a, b) = gap(0.0, 500.0, &mut [(0.0, 900.0)]);
        assert!(b - a <= 0.0);
    }

    #[test]
    fn the_pictures() {
        for look in [Look::Chasers, Look::Blossom] {
            let (canvas, cats, scene) = draw(look);
            assert_eq!(canvas.px.len(), canvas.size[0] * canvas.size[1]);
            assert!(canvas.px.len() < 64 * 1024);
            for [x, y, w, h] in cats
                .into_iter()
                .flatten()
                .chain(scene.into_iter().flatten())
            {
                assert!(x + w <= canvas.size[0] && y + h <= canvas.size[1]);
                let seen = (y..y + h)
                    .flat_map(|y| (x..x + w).map(move |x| (x, y)))
                    .any(|(x, y)| canvas.px[y * canvas.size[0] + x].a() > 0);
                assert!(seen);
            }
        }
    }

    #[test]
    fn looks_are_stored() {
        for look in [Look::Off, Look::Chasers, Look::Blossom] {
            assert_eq!(Look::read(&look.number().to_string()), look);
            assert!(look.number() < LOOKS.len());
        }
        assert_eq!(Look::read("dogs"), Look::Off);
    }
}
