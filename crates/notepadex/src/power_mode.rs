//! Plugins > Power Mode Effects, NotepadEX's own: typing throws sparks,
//! shakes the text, sets off fireworks and so on. One switch turns all of it
//! on and off, and every effect ([`Effect`]) has a switch of its own.
//!
//! It is off at first, and then costs nothing: no state is kept and no frame
//! is asked for. While it is on, a key never waits for an effect. The frame
//! that shows the letter is one between two others ([`crate::frame_rate`]).
//! It shows the effects exactly as they were in the frame before, so that
//! only the letter is drawn anew ([`crate::repaint`]), and the effects move
//! on in the next one, which comes when it would without the key. All
//! particles are one
//! [`Mesh`], there are never more than [`MOST`], and once the last one is
//! gone nothing is drawn again until the next key.
//!
//! All of them start at the caret and fall down from there. Only the Combo
//! Counter has its place in a corner.
//!
//! What is typed is told from the document's revision and length, looked at
//! once a frame. What others or a program write into the document sets
//! nothing off, as no key came with it.
//!
//! Turning it on is asking for something that moves, so it does although
//! animations are off in Preferences > MISC. at first, and also when Windows
//! has its animation effects off. Each effect has a switch for who wants less.

use egui::emath::GuiRounding;
use egui::layers::ShapeIdx;
use egui::{
    pos2, vec2, Align2, Color32, Event, FontId, Key, Mesh, Painter, Pos2, Rect, Shape, Vec2,
};
use nex_core::Document;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const TITLE: &str = "Power Mode Effects";
pub const ID_ON: i32 = 913_800;
const ID_EFFECT: i32 = 913_801;
const ID_ABOUT: i32 = 913_820;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Shake,
    Sparks,
    Explosions,
    Shockwaves,
    Flames,
    Fireworks,
    Confetti,
    Combo,
    Fiesta,
}

/// The Plugins > Power Mode Effects submenu: (id, title); "-" is a
/// separator. An effect has the number of its [`Effect`].
pub const MENU: &[(i32, &str)] = &[
    (ID_ON, "Turn On Power Mode"),
    (0, "-"),
    (ID_EFFECT, "Screen Shake"),
    (ID_EFFECT + 1, "Sparks"),
    (ID_EFFECT + 2, "Explosions on Delete"),
    (ID_EFFECT + 3, "Shockwaves on New Line"),
    (ID_EFFECT + 4, "Flames"),
    (ID_EFFECT + 5, "Fireworks"),
    (ID_EFFECT + 8, "Fiesta Opening"),
    (ID_EFFECT + 6, "Confetti on Save"),
    (ID_EFFECT + 7, "Combo Counter"),
    (0, "-"),
    (ID_ABOUT, "About"),
];
const EFFECTS: i32 = Effect::Fiesta as i32 + 1;

/// Seconds between two frames while something moves.
const FRAME: f32 = 1.0 / 60.0;
/// The same while only the bar of the Combo Counter does.
const SLOW: f32 = 1.0 / 20.0;
/// Seconds that the shaken text stays in one place, a little less than two
/// frames: each time all of it is drawn anew, and without a graphics card that
/// is most of the work.
const SHAKES: f32 = 1.8 / 60.0;
/// A key holds the effects up only when they moved within this time: two
/// frames and a little more, so that they never miss more than one, also when
/// a key comes with every frame.
const HELD: f64 = 2.5 / 60.0;
/// Seconds without a key after which a combo is over.
const COMBO: f64 = 3.0;
/// From this combo on the caret is in flames,
const HOT: u32 = 10;
/// and at every one of these there are fireworks.
const ROCKET: u32 = 25;
/// Never more particles than this.
const MOST: usize = 1200;
/// From this combo on there is a fiesta at every one of these.
const PARTY: u32 = 100;
/// Seconds of the fiesta, when its fireworks go off, with how many small ones,
/// and the pairs of paper it throws in a second.
const FIESTA: f32 = 2.8;
const VOLLEYS: [(f32, u32); 5] = [(0.0, 0), (0.6, 1), (1.2, 1), (1.8, 1), (2.4, 3)];
const PAPER: f32 = 35.0;
/// What pulls everything down, in points per second, every second.
const WEIGHT: f32 = 900.0;
/// How large all effects are.
const SCALE: f32 = 0.55;
/// How quickly they follow the caret: most of the way in a 30th of a second.
const FOLLOW: f32 = 30.0;
/// How solid they are at most: the text behind them can be read.
const OPACITY: f32 = 0.6;

/// The fiesta is still to come: at the start of the program, and once Power
/// Mode or the fiesta is turned on. The editor one works in takes it.
static OPENING: AtomicBool = AtomicBool::new(true);

const BRIGHT: [Color32; 7] = [
    Color32::from_rgb(0xFF, 0x3B, 0x5C),
    Color32::from_rgb(0xFF, 0x8A, 0x1F),
    Color32::from_rgb(0xF5, 0xBE, 0x0B),
    Color32::from_rgb(0x22, 0xC5, 0x5E),
    Color32::from_rgb(0x12, 0xB5, 0xE5),
    Color32::from_rgb(0x5B, 0x7C, 0xFF),
    Color32::from_rgb(0xD0, 0x4B, 0xF2),
];
const FIRE: [Color32; 3] = [BRIGHT[0], BRIGHT[1], BRIGHT[2]];

/// What is set in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub on: bool,
    /// A bit for each [`Effect`].
    effects: u16,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            on: false,
            effects: (1 << EFFECTS) - 1,
        }
    }
}

impl Options {
    pub fn has(self, effect: Effect) -> bool {
        self.effects & (1 << effect as u16) != 0
    }

    pub fn set(&mut self, effect: Effect, on: bool) {
        let bit = 1 << effect as u16;
        self.effects = if on {
            self.effects | bit
        } else {
            self.effects & !bit
        };
    }
}

/// The bit of the effect a command is for.
fn bit_of(id: i32) -> Option<u16> {
    let n = id - ID_EFFECT;
    (0..EFFECTS).contains(&n).then(|| 1 << n)
}

/// Whether the menu entry has a check mark; none for other commands.
pub fn checked(o: Options, id: i32) -> Option<bool> {
    if id == ID_ON {
        return Some(o.on);
    }
    bit_of(id).map(|bit| o.effects & bit != 0)
}

/// The commands of the submenu. False for any other command.
pub fn run(app: &mut crate::app::App, id: i32) -> bool {
    let o = &mut app.settings.power;
    if id == ID_ON {
        o.on = !o.on;
        OPENING.store(o.on, Ordering::Relaxed);
    } else if let Some(bit) = bit_of(id) {
        o.effects ^= bit;
        if bit == 1 << Effect::Fiesta as u16 {
            OPENING.store(o.has(Effect::Fiesta), Ordering::Relaxed);
        }
    } else if id == ID_ABOUT {
        app.dialogs.message(
            TITLE,
            "Power Mode Effects for NotepadEX\nTyping shakes the text and throws sparks. \
             Keep going without a pause: the caret catches fire at a combo of 10, and there \
             are fireworks at every 25 and a fiesta at every 100.",
        );
    } else {
        return false;
    }
    true
}

/// The user saved the document of tab `index`: told in a frame, before the
/// editor is drawn.
pub fn saved(app: &mut crate::app::App, index: usize) {
    if let Some(state) = app.tabs[index].view.power.as_deref_mut() {
        state.pending.push(Happened::Saved);
    }
}

// ----- what flies around ----------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    /// A square that turns.
    Bit { turn: f32 },
    /// A soft round light that grows smaller.
    Glow,
    /// A line as long as it is fast.
    Streak,
    /// A circle that grows to this many points.
    Ring { to: f32 },
    /// Not seen: bursts so far from the caret when its time is over.
    Fuse { beside: Vec2, strong: f32 },
    /// A paper ribbon that waves behind itself.
    Ribbon,
}

#[derive(Debug, Clone, Copy)]
struct Particle {
    look: Look,
    at: Pos2,
    speed: Vec2,
    /// Points per second, every second.
    falls: f32,
    /// How much of the speed is lost in a second.
    drag: f32,
    size: f32,
    colour: Color32,
    age: f32,
    life: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Happened {
    Typed,
    Deleted { chars: usize },
    NewLine,
    Saved,
    Fiesta,
}

/// The effects of an editor.
#[derive(Debug, Clone)]
pub struct State {
    /// The document's lineage, revision, characters and lines seen last.
    seen: (u64, u64, usize, usize),
    /// When a key came last, and when one last changed the text.
    key: f64,
    typed: f64,
    /// When the effects moved last.
    stepped: f64,
    pending: Vec<Happened>,
    combo: u32,
    particles: Vec<Particle>,
    /// The particles as drawn last.
    mesh: Arc<Mesh>,
    /// How strongly the text shakes, and where it is because of that.
    shake: f32,
    /// Seconds since it went to another place.
    shaken: f32,
    offset: Vec2,
    dice: u32,
    /// The seconds of the fiesta that are over, while there is one.
    fiesta: Option<f32>,
    /// Where the caret is, if it is in sight: all effects start there.
    caret: Option<Rect>,
    /// The middle of all that is in the air: it glides after the caret.
    middle: Option<Pos2>,
}

impl State {
    fn new(seen: (u64, u64, usize, usize), now: f64) -> State {
        State {
            seen,
            key: f64::NEG_INFINITY,
            typed: f64::NEG_INFINITY,
            stepped: now,
            pending: Vec::new(),
            combo: 0,
            particles: Vec::new(),
            mesh: Default::default(),
            shake: 0.0,
            shaken: SHAKES,
            offset: Vec2::ZERO,
            dice: 0x9E37_79B9,
            fiesta: None,
            caret: None,
            middle: None,
        }
    }

    /// Anything from `a` to `b`.
    fn any(&mut self, a: f32, b: f32) -> f32 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 17;
        self.dice ^= self.dice << 5;
        a + (b - a) * (self.dice >> 8) as f32 / (1u32 << 24) as f32
    }

    fn one_of(&mut self, colours: &[Color32]) -> Color32 {
        let n = self.any(0.0, colours.len() as f32) as usize;
        colours[n.min(colours.len() - 1)]
    }

    /// Everything that flies comes through here, and is made [`SCALE`] as
    /// large and as far-reaching as it is written down.
    fn add(&mut self, mut p: Particle) {
        p.speed *= SCALE;
        p.falls *= SCALE;
        p.size *= 0.5 + 0.5 * SCALE;
        if let Look::Ring { to } = &mut p.look {
            *to *= SCALE;
        }
        if self.particles.len() < MOST {
            self.particles.push(p);
        }
    }

    /// Squares thrown from `at`: `up` points a second, and to all sides.
    fn throw(&mut self, n: usize, at: Pos2, up: f32, wide: f32, colours: &[Color32]) {
        for i in 0..n {
            let side = if i % 2 == 0 { 1.0 } else { -1.0 };
            let speed = vec2(side * self.any(0.0, wide), -self.any(up * 0.3, up));
            let p = Particle {
                look: Look::Bit {
                    turn: self.any(-12.0, 12.0),
                },
                at,
                speed,
                falls: 520.0,
                drag: 0.8,
                size: self.any(2.5, 5.5),
                colour: self.one_of(colours),
                age: 0.0,
                life: self.any(0.35, 0.8),
            };
            self.add(p);
        }
    }

    fn ring(&mut self, at: Pos2, to: f32, colour: Color32) {
        self.add(Particle {
            look: Look::Ring { to },
            at,
            speed: Vec2::ZERO,
            falls: 0.0,
            drag: 0.0,
            size: 3.0,
            colour,
            age: 0.0,
            life: 0.45,
        });
    }

    /// A burst at the caret, and then `n` pairs of small ones around it.
    fn fireworks(&mut self, n: u32) {
        self.fuse(Vec2::ZERO, 1.0, 0.01);
        for i in 1..=n {
            let beside = vec2(self.any(24.0, 44.0), self.any(-18.0, 18.0));
            for side in [-1.0, 1.0] {
                self.fuse(beside * side, 0.45, 0.16 * i as f32);
            }
        }
    }

    fn fuse(&mut self, beside: Vec2, strong: f32, life: f32) {
        let Some(caret) = self.caret else {
            return;
        };
        let p = Particle {
            look: Look::Fuse { beside, strong },
            at: caret.center() + beside,
            speed: Vec2::ZERO,
            falls: 0.0,
            drag: 0.0,
            size: 0.0,
            colour: self.one_of(&BRIGHT),
            age: 0.0,
            life,
        };
        self.add(p);
    }

    /// Thrown with the speed `p` has, and another one the opposite way, a
    /// little different so that it does not look like a mirror. Both are
    /// thrown as much higher as they fall ([`lift`]): so the middle of all
    /// of them is where they start, and not above or below.
    fn both_ways(&mut self, p: Particle) {
        let up = vec2(0.0, lift(p.falls, p.drag, p.life));
        let out = p.speed;
        let other = Particle {
            speed: -out * self.any(0.85, 1.15) - up,
            look: match p.look {
                Look::Bit { .. } => Look::Bit {
                    turn: self.any(-9.0, 9.0),
                },
                look => look,
            },
            // (a burst has its colours)
            colour: match p.look {
                Look::Streak => p.colour,
                _ => self.one_of(&BRIGHT),
            },
            ..p
        };
        self.add(Particle {
            speed: out - up,
            ..p
        });
        self.add(other);
    }

    /// Any direction, so fast.
    fn away(&mut self, slow: f32, fast: f32) -> Vec2 {
        Vec2::angled(self.any(0.0, std::f32::consts::TAU)) * self.any(slow, fast)
    }

    fn burst(&mut self, at: Pos2, strong: f32, colour: Color32) {
        let other = self.one_of(&BRIGHT);
        for n in 0..(34.0 * strong) as usize {
            let speed = self.away(60.0, 380.0) * strong;
            let p = Particle {
                look: Look::Streak,
                at,
                speed,
                falls: WEIGHT * 0.45,
                drag: 1.8,
                size: 2.6,
                colour: if n % 3 == 0 { other } else { colour },
                age: 0.0,
                life: self.any(0.7, 1.3),
            };
            self.both_ways(p);
        }
    }

    /// Paper thrown from the caret to all sides, that flutters down.
    fn confetti(&mut self, pairs: usize) {
        let Some(caret) = self.caret else {
            return;
        };
        for _ in 0..pairs {
            let p = Particle {
                look: Look::Bit {
                    turn: self.any(-9.0, 9.0),
                },
                at: caret.center(),
                speed: self.away(30.0, 330.0),
                falls: WEIGHT * 0.6,
                drag: 1.8,
                size: self.any(4.0, 7.0),
                colour: self.one_of(&BRIGHT),
                age: 0.0,
                life: self.any(1.0, 1.8),
            };
            self.both_ways(p);
        }
    }

    fn ribbons(&mut self, pairs: usize) {
        let Some(caret) = self.caret else {
            return;
        };
        for _ in 0..pairs {
            let p = Particle {
                look: Look::Ribbon,
                at: caret.center(),
                speed: self.away(100.0, 330.0),
                falls: WEIGHT * 0.5,
                drag: 1.8,
                size: self.any(3.0, 4.5),
                colour: self.one_of(&BRIGHT),
                age: 0.0,
                life: self.any(1.4, 2.1),
            };
            self.both_ways(p);
        }
    }

    /// The next `dt` seconds of the fiesta: a fountain of paper where the
    /// caret is now, and bursts in the middle of it.
    fn party(&mut self, dt: f32) {
        let Some(from) = self.fiesta else {
            return;
        };
        let to = from + dt;
        for (at, n) in VOLLEYS {
            if (from..to).contains(&at) {
                self.fireworks(n);
                self.ribbons(2);
            }
        }
        let thrown = |t: f32| (t * PAPER) as usize;
        self.confetti(thrown(to) - thrown(from));
        self.fiesta = (to < FIESTA).then_some(to);
    }

    /// What happened since the last step sets the effects off.
    fn set_off(&mut self, o: Options, caret: Option<Rect>) {
        self.caret = caret;
        for what in std::mem::take(&mut self.pending) {
            if what == Happened::Saved {
                if o.has(Effect::Confetti) {
                    self.confetti(45);
                }
                continue;
            }
            if what == Happened::Fiesta {
                self.fiesta = Some(0.0);
                continue;
            }
            self.combo = self.combo.saturating_add(1);
            if o.has(Effect::Fiesta) && self.combo.is_multiple_of(PARTY) {
                self.fiesta = Some(0.0);
            }
            // the higher the combo, the more of everything
            let heat = (self.combo as f32 / 60.0).min(1.0);
            if o.has(Effect::Shake) {
                let hit = match what {
                    Happened::Typed => 1.6 + 2.4 * heat,
                    _ => 3.0 + 3.0 * heat,
                };
                self.shake = self.shake.max(hit);
            }
            if o.has(Effect::Fireworks) && self.combo.is_multiple_of(ROCKET) {
                self.fireworks((self.combo / ROCKET).min(4));
            }
            let Some(at) = caret.map(|r| r.center()) else {
                continue;
            };
            match what {
                Happened::Deleted { chars } if o.has(Effect::Explosions) => {
                    let n = (10 + chars * 2).min(60);
                    self.throw(n, at, 260.0, 230.0, &FIRE);
                    self.ring(at, 26.0, BRIGHT[1]);
                }
                Happened::NewLine if o.has(Effect::Shockwaves) => {
                    self.ring(at, 90.0 + 90.0 * heat, BRIGHT[4]);
                    self.ring(at, 50.0 + 60.0 * heat, BRIGHT[5]);
                }
                Happened::Typed | Happened::NewLine if o.has(Effect::Sparks) => {
                    let n = 5 + (9.0 * heat) as usize;
                    self.throw(n, at, 230.0, 110.0, &BRIGHT);
                }
                _ => {}
            }
        }
    }

    /// Takes what is in the air along to where the caret is now, so that it
    /// stays in the middle while one types.
    fn follow(&mut self, dt: f32) {
        let Some(caret) = self.caret.map(|c| c.center()) else {
            // (out of sight: nothing to follow until it is back)
            self.middle = None;
            return;
        };
        let from = self.middle.unwrap_or(caret);
        let by = match self.particles.is_empty() {
            true => caret - from,
            false => (caret - from) * (1.0 - (-dt * FOLLOW).exp()),
        };
        self.middle = Some(from + by);
        for p in &mut self.particles {
            p.at += by;
        }
    }

    /// Moves everything on by `dt` seconds.
    fn step(&mut self, dt: f32) {
        self.follow(dt);
        self.party(dt);
        let mut done = Vec::new();
        self.particles.retain_mut(|p| {
            p.age += dt;
            p.speed *= 1.0 - (p.drag * dt).min(1.0);
            p.speed.y += p.falls * dt;
            p.at += p.speed * dt;
            let there = p.age < p.life;
            if let (false, Look::Fuse { beside, strong }) = (there, p.look) {
                done.push((p.at, beside, strong, p.colour));
            }
            there
        });
        for (at, beside, strong, colour) in done {
            // (it may have moved on since)
            let at = self.caret.map_or(at, |c| c.center() + beside);
            self.burst(at, strong, colour);
        }
        self.shake *= (-9.0 * dt).exp();
        if self.shake < 0.4 {
            self.shake = 0.0;
        }
        self.shaken += dt;
        if self.shake == 0.0 {
            self.offset = Vec2::ZERO;
        } else if self.shaken >= SHAKES {
            self.shaken = 0.0;
            let angle = self.any(0.0, std::f32::consts::TAU);
            self.offset = Vec2::angled(angle) * self.shake;
        }
    }

    /// A thin flame on top of the caret, as on a candle: the letters beside
    /// the caret stay free.
    fn flames(&mut self, caret: Rect) {
        let n = 1 + (self.combo > 40) as usize + (self.combo > 80) as usize;
        for _ in 0..n {
            let p = Particle {
                look: Look::Glow,
                at: pos2(caret.center().x + self.any(-1.0, 1.0), caret.top() + 1.0),
                speed: vec2(self.any(-7.0, 7.0), -self.any(30.0, 80.0)),
                falls: 0.0,
                drag: 0.0,
                size: self.any(3.0, 4.5),
                colour: self.one_of(&FIRE),
                age: 0.0,
                life: self.any(0.25, 0.5),
            };
            self.add(p);
        }
    }

    /// All particles as triangles.
    fn draw(&self) -> Mesh {
        let mut m = Mesh::default();
        for p in &self.particles {
            let left = (1.0 - p.age / p.life).clamp(0.0, 1.0);
            let colour = p.colour.gamma_multiply(solid(left) * OPACITY);
            match p.look {
                Look::Bit { turn } => {
                    // it flutters: one side seems to turn away
                    let along = Vec2::angled(turn * p.age) * p.size * 0.5;
                    let flat = 0.45 + 0.55 * (turn * p.age * 0.7).cos().abs();
                    quad(&mut m, p.at, along, along.rot90() * flat, colour);
                }
                Look::Fuse { .. } => {}
                Look::Streak => {
                    // no longer than the way it has come
                    let along = p.speed * p.age.min(0.035);
                    let across = p.speed.normalized().rot90() * p.size * 0.5;
                    quad(&mut m, p.at, along, across, colour);
                }
                Look::Glow => {
                    let r = p.size * (0.3 + 0.7 * left);
                    let first = m.vertices.len() as u32;
                    m.colored_vertex(p.at, colour.gamma_multiply(0.8));
                    for n in 0..10 {
                        let to = Vec2::angled(n as f32 * std::f32::consts::TAU / 10.0) * r;
                        m.colored_vertex(p.at + to, Color32::TRANSPARENT);
                        m.add_triangle(first, first + 1 + n, first + 1 + (n + 1) % 10);
                    }
                }
                Look::Ribbon => {
                    // as long before as behind the place it is at
                    // (it is still rolled up as it starts)
                    let out = (p.age * 5.0).min(1.0);
                    let back = (-p.speed.normalized() * 3.5 + vec2(0.0, -0.8)) * out;
                    let side = back.normalized().rot90();
                    let place = |n: usize| {
                        let wave = (p.age * 9.0 - n as f32 * 0.9).sin() * 3.5 * out;
                        p.at + back * (n as f32 - 6.0) + side * wave
                    };
                    for n in 0..12 {
                        let (a, b) = (place(n), place(n + 1));
                        let along = (b - a) * 0.5;
                        let across = along.normalized().rot90() * p.size * 0.5;
                        quad(&mut m, a + along, along, across, colour);
                    }
                }
                Look::Ring { to } => {
                    let gone = 1.0 - left;
                    let r = to * (1.0 - (1.0 - gone).powi(3));
                    ring(&mut m, p.at, r, p.size * (0.4 + left), colour);
                }
            }
        }
        m
    }
}

/// How solid something is with this part of its time left: all of it for the
/// first half.
fn solid(left: f32) -> f32 {
    (left * 2.0).min(1.0)
}

/// How fast something has to be thrown up to be as far above as below where
/// it started, over the time it is seen.
fn lift(falls: f32, drag: f32, life: f32) -> f32 {
    const N: usize = 16;
    let (mut fallen, mut risen) = (0.0, 0.0);
    for n in 0..N {
        let part = (n as f32 + 0.5) / N as f32;
        let t = part * life;
        // how far a speed of one goes until then
        let way = (1.0 - (-drag * t).exp()) / drag;
        fallen += solid(1.0 - part) * falls * (t - way) / drag;
        risen += solid(1.0 - part) * way;
    }
    fallen / risen
}

fn quad(m: &mut Mesh, at: Pos2, a: Vec2, b: Vec2, colour: Color32) {
    let first = m.vertices.len() as u32;
    for corner in [at - a - b, at + a - b, at + a + b, at - a + b] {
        m.colored_vertex(corner, colour);
    }
    m.add_triangle(first, first + 1, first + 2);
    m.add_triangle(first, first + 2, first + 3);
}

/// A circle with soft edges.
fn ring(m: &mut Mesh, at: Pos2, r: f32, thick: f32, colour: Color32) {
    const N: u32 = 48;
    let first = m.vertices.len() as u32;
    for n in 0..N {
        let to = Vec2::angled(n as f32 * std::f32::consts::TAU / N as f32);
        m.colored_vertex(at + to * (r - thick).max(0.0), Color32::TRANSPARENT);
        m.colored_vertex(at + to * r, colour);
        m.colored_vertex(at + to * (r + thick), Color32::TRANSPARENT);
        let (a, b) = (first + n * 3, first + (n + 1) % N * 3);
        for k in [0, 1] {
            m.add_triangle(a + k, a + k + 1, b + k);
            m.add_triangle(a + k + 1, b + k + 1, b + k);
        }
    }
}

/// Whether the effects stay as they are in this frame: that of a key which
/// comes between two others.
fn holds(key: bool, since: f64) -> bool {
    key && since < HELD
}

// ----- in the editor --------------------------------------------------------

/// After the text is drawn, as the shapes from the one numbered `first` on:
/// notes what was typed, moves the effects on and draws them. `caret` is
/// where the caret is, if it is in sight, and `above` the room that the top of
/// the corner has to leave.
pub fn show(
    state: &mut Option<Box<State>>,
    o: Options,
    painter: &Painter,
    doc: &Document,
    caret: Option<Rect>,
    first: usize,
    above: f32,
) {
    if !o.on {
        *state = None;
        return;
    }
    let ctx = painter.ctx().clone();
    let area = painter.clip_rect();
    let (now, key, focused) = ctx.input(|i| {
        let key = |e: &Event| match e {
            Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Ime(_) => true,
            // Ctrl+S is no typing, so that its frames are not held up
            Event::Key { key, pressed, .. } => *pressed && *key != Key::S,
            _ => false,
        };
        (i.time, i.events.iter().any(key), i.focused)
    });
    let seen = (
        doc.lineage(),
        doc.revision(),
        doc.len_chars(),
        doc.len_lines(),
    );
    let s = state.get_or_insert_with(|| Box::new(State::new(seen, now)));

    // ---- what was typed
    if key {
        s.key = now;
    }
    let before = std::mem::replace(&mut s.seen, seen);
    let changed = before.0 == seen.0 && before.1 != seen.1;
    // (a command of a key can change the text a frame later)
    let typed = changed && now - s.key < 0.2;
    if typed {
        s.typed = now;
        s.pending.push(if seen.2 < before.2 {
            Happened::Deleted {
                chars: before.2 - seen.2,
            }
        } else if seen.3 > before.3 {
            Happened::NewLine
        } else {
            Happened::Typed
        });
    }

    // the opening, seen from its start: once there is a caret
    let opens = focused && caret.is_some();
    if opens && OPENING.swap(false, Ordering::Relaxed) && o.has(Effect::Fiesta) {
        s.pending.push(Happened::Fiesta);
    }

    // ---- the effects move on, but not in the frame of a key: of one that
    // only moves the caret neither
    let since = now - s.stepped;
    let hold = holds(typed || key, since);
    if !hold {
        s.stepped = now;
        // a long pause is not made up for
        let dt = (since as f32).clamp(0.0, 0.05);
        if now - s.typed > COMBO {
            s.combo = 0;
        }
        if focused {
            s.set_off(o, caret);
            s.step(dt);
            let hot = o.has(Effect::Flames) && s.combo >= HOT && now - s.typed < 1.0;
            if let Some(caret) = caret.filter(|_| hot) {
                s.flames(caret);
            }
        } else {
            // none left hanging in a window that is not the one in front
            s.pending.clear();
            s.particles.clear();
            s.fiesta = None;
            (s.shake, s.offset) = (0.0, Vec2::ZERO);
        }
        s.mesh = Arc::new(s.draw());
    }

    // ---- drawn
    let offset = s.offset.round_to_pixels(ctx.pixels_per_point());
    if offset != Vec2::ZERO {
        let layer = painter.layer_id();
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            for i in first..list.next_idx().0 {
                list.mutate_shape(ShapeIdx(i), |c| c.shape.translate(offset));
            }
        });
    }
    if !s.mesh.is_empty() {
        painter.add(Shape::Mesh(s.mesh.clone()));
    }
    let counts = o.has(Effect::Combo) && s.combo > 1;
    if counts {
        let left = 1.0 - ((s.stepped - s.typed) / COMBO).clamp(0.0, 1.0) as f32;
        let area = area.with_min_y(area.top() + above);
        counter(painter, area, s.combo, left);
    }

    // ---- the next frame
    let moving =
        !s.particles.is_empty() || s.fiesta.is_some() || s.shake > 0.0 || s.offset != Vec2::ZERO;
    if !focused {
        return;
    }
    if moving || !s.pending.is_empty() {
        crate::frame_rate::again(&ctx, FRAME);
    } else if counts {
        crate::frame_rate::again(&ctx, SLOW);
    }
}

/// The combo in the top right corner, and how much time is left for the
/// next key.
fn counter(painter: &Painter, area: Rect, combo: u32, left: f32) {
    let colour = BRIGHT[(combo / ROCKET) as usize % BRIGHT.len()];
    let at = area.right_top() + vec2(-24.0, 10.0);
    let r = painter.text(
        at,
        Align2::RIGHT_TOP,
        format!("{combo}x"),
        FontId::proportional(34.0),
        colour,
    );
    let bar = Rect::from_min_size(pos2(at.x - 90.0, r.bottom() + 2.0), vec2(90.0, 4.0));
    painter.rect_filled(bar, 2.0, colour.gamma_multiply(0.25));
    let rest = Rect::from_min_max(pos2(bar.right() - bar.width() * left, bar.top()), bar.max);
    painter.rect_filled(rest, 2.0, colour);
}

#[cfg(test)]
impl State {
    pub fn combo(&self) -> u32 {
        self.combo
    }

    pub fn flying(&self) -> usize {
        self.particles.len()
    }

    /// The middle of all that is seen flying.
    pub fn middle(&self) -> Pos2 {
        let (mut sum, mut all) = (Vec2::ZERO, 0.0);
        for p in &self.particles {
            if !matches!(p.look, Look::Fuse { .. }) {
                let much = solid((1.0 - p.age / p.life).max(0.0)) * p.size;
                sum += p.at.to_vec2() * much;
                all += much;
            }
        }
        (sum / all).to_pos2()
    }

    pub fn offset(&self) -> Vec2 {
        self.offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Effect; EFFECTS as usize] = [
        Effect::Shake,
        Effect::Sparks,
        Effect::Explosions,
        Effect::Shockwaves,
        Effect::Flames,
        Effect::Fireworks,
        Effect::Confetti,
        Effect::Combo,
        Effect::Fiesta,
    ];

    #[test]
    fn every_effect_has_its_switch() {
        let mut o = Options::default();
        assert!(!o.on);
        for (n, e) in ALL.into_iter().enumerate() {
            let id = ID_EFFECT + n as i32;
            assert!(MENU.iter().any(|(i, _)| *i == id));
            assert_eq!(checked(o, id), Some(true));
            o.set(e, false);
            assert_eq!(checked(o, id), Some(false));
            assert!(!o.has(e));
            // the others stay as they are
            assert!(ALL[n + 1..].iter().all(|e| o.has(*e)));
        }
        assert_eq!(checked(o, ID_ON), Some(false));
        assert_eq!(checked(o, ID_ABOUT), None);
    }

    /// A key gets its frame without the effects in it, but they never miss two
    /// of their own.
    #[test]
    fn a_key_holds_no_frame_up() {
        let frame = f64::from(FRAME);
        assert!(holds(true, 0.001) && holds(true, frame));
        assert!(!holds(true, frame * 3.0) && !holds(true, 1.0));
        assert!(!holds(false, 0.001));
    }

    /// However much is typed there is an end to the particles, and all of
    /// them go.
    #[test]
    fn never_too_many_and_none_for_ever() {
        let caret = Rect::from_min_size(pos2(200.0, 200.0), vec2(1.0, 18.0));
        let mut s = State::new((0, 0, 0, 0), 0.0);
        let o = Options {
            on: true,
            ..Default::default()
        };
        for n in 0..500 {
            s.pending.push(match n % 5 {
                0 => Happened::Typed,
                1 => Happened::Deleted { chars: 1_000_000 },
                2 => Happened::NewLine,
                3 if n < 9 => Happened::Fiesta,
                _ => Happened::Saved,
            });
            s.set_off(o, Some(caret));
            s.flames(caret);
            s.step(FRAME);
            assert!(s.particles.len() <= MOST);
            assert!(s.offset.length() <= 6.5);
            let m = s.draw();
            assert!(
                m.is_valid()
                    && m.vertices
                        .iter()
                        .all(|v| v.pos.is_finite() && v.color.a() <= 153)
            );
        }
        for _ in 0..400 {
            s.step(FRAME);
        }
        assert!(s.particles.is_empty() && s.offset == Vec2::ZERO);
        assert!(s.draw().is_empty());
    }

    /// Fireworks, confetti and the fiesta start at the caret and keep it in
    /// their middle, and what is left of them ends below it.
    #[test]
    fn around_the_caret_and_down() {
        let caret = Rect::from_min_size(pos2(500.0, 400.0), vec2(1.0, 18.0));
        for what in [Happened::Saved, Happened::Fiesta, Happened::Typed] {
            let mut s = State::new((0, 0, 0, 0), 0.0);
            let mut o = Options {
                on: true,
                ..Default::default()
            };
            o.set(Effect::Sparks, false);
            s.combo = ROCKET - 1;
            s.pending.push(what);
            s.set_off(o, Some(caret));
            s.step(0.001);
            let near = |p: &Particle| match p.look {
                // the small bursts around the main one
                Look::Fuse { beside, .. } => beside.length() < 60.0,
                _ => p.at.distance(caret.center()) < 3.0,
            };
            assert!(!s.particles.is_empty() || what == Happened::Fiesta);
            assert!(s.particles.iter().all(near), "{what:?}");
            let (mut above, mut last) = (0.0f32, 0.0);
            for _ in 0..600 {
                s.step(FRAME);
                for p in &s.particles {
                    let by = p.at - caret.center();
                    assert!(by.x.abs() < 150.0 && by.y < 360.0, "{what:?} {by:?}");
                    above = above.max(-by.y);
                }
                let sides: f32 = s.particles.iter().map(|p| p.at.x - 500.5).sum();
                let aside = sides / s.particles.len().max(1) as f32;
                assert!(
                    s.particles.len() < 60 || aside.abs() < 8.0,
                    "{what:?} {aside}"
                );
                if !s.particles.is_empty() {
                    let sum: f32 = s.particles.iter().map(|p| p.at.y).sum();
                    last = sum / s.particles.len() as f32;
                }
            }
            assert!((20.0..140.0).contains(&above), "{what:?} {above}");
            assert!(last > caret.bottom(), "{what:?} {last}");
            assert!(s.particles.is_empty());
        }
    }

    /// The caret moves on with every letter, and what is in the air with it.
    #[test]
    fn they_follow_the_caret() {
        let at = |x: f32| Rect::from_min_size(pos2(x, 400.0), vec2(1.0, 18.0));
        let mut s = State::new((0, 0, 0, 0), 0.0);
        let mut o = Options::default();
        o.set(Effect::Shake, false);
        s.pending.push(Happened::Saved);
        s.set_off(o, Some(at(300.0)));
        // ten letters a second for half a second, each 8 points wide
        let mut x = 300.0;
        for n in 1..=30 {
            if n % 6 == 0 {
                x += 8.0;
            }
            s.set_off(o, Some(at(x)));
            s.step(FRAME);
            assert!(s.particles.len() > 60);
            let middle = s.middle().x;
            assert!((middle - x).abs() < 12.0, "{middle} for {x}");
        }
        for _ in 0..6 {
            s.set_off(o, Some(at(x)));
            s.step(FRAME);
        }
        let middle = s.middle().x;
        assert!((middle - x).abs() < 6.0, "{middle} for {x}");
        // out of sight, and back somewhere else: no leap
        s.set_off(o, None);
        s.step(FRAME);
        s.set_off(o, Some(at(900.0)));
        s.step(FRAME);
        assert!((s.middle().x - x).abs() < 12.0);
    }

    /// The middle of the fiesta and of the fireworks is the caret, not a
    /// place above it.
    #[test]
    fn the_caret_is_the_middle() {
        let caret = Rect::from_min_size(pos2(500.0, 400.0), vec2(1.0, 18.0));
        for what in [Happened::Saved, Happened::Fiesta, Happened::Typed] {
            let mut s = State::new((0, 0, 0, 0), 0.0);
            let mut o = Options::default();
            o.set(Effect::Sparks, false);
            o.set(Effect::Flames, false);
            s.combo = ROCKET - 1;
            s.pending.push(what);
            s.set_off(o, Some(caret));
            let (mut sum, mut n, mut most) = (Vec2::ZERO, 0.0, 0.0f32);
            loop {
                s.step(FRAME);
                if s.particles.is_empty() {
                    break;
                }
                let much: f32 = (s.particles.iter())
                    .map(|p| solid((1.0 - p.age / p.life).max(0.0)) * p.size)
                    .sum();
                if much > 0.0 {
                    let by = s.middle() - caret.center();
                    sum += by * much;
                    n += much;
                    // the fiesta goes on: at any time
                    if s.fiesta.is_some_and(|t| t > 0.3) {
                        most = most.max(by.length());
                    }
                }
            }
            let by = sum / n;
            assert!(by.length() < 4.0, "{what:?} {by:?}");
            assert!(most < 16.0, "{what:?} {most}");
        }
    }
}
