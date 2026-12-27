//! Plugins > Power Mode Effects, NotepadEX's own: typing throws sparks,
//! shakes the text, sets off fireworks and so on. One switch turns all of it
//! on and off, and every effect ([`Effect`]) has a switch of its own.
//!
//! It is off at first, and then costs nothing: no state is kept and no frame
//! is asked for. While it is on, a key never waits for an effect. The frame
//! that shows the letter shows the effects exactly as they were in the frame
//! before, so that only the letter is drawn anew ([`crate::repaint`]); what
//! the key sets off starts in the frame after it. All particles are one
//! [`Mesh`], there are never more than [`MOST`], and once the last one is
//! gone nothing is drawn again until the next key.
//!
//! What is typed is told from the document's revision and length, looked at
//! once a frame. What others or a program write into the document sets
//! nothing off, as no key came with it.
//!
//! Turning it on is asking for something that moves, so it does although
//! animations are off in Preferences > MISC. at first. With the animation
//! effects of Windows turned off only the Combo Counter is left
//! ([`crate::motion::system_off`]).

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
/// Keys that come faster than the frames hold the effects up no longer
/// than this.
const HELD: f64 = 0.1;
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
/// Seconds of the fiesta, and when its rockets rise: how many at once.
const FIESTA: f32 = 4.2;
const VOLLEYS: [(f32, u32); 5] = [(0.1, 3), (0.7, 4), (1.3, 5), (1.9, 4), (2.6, 9)];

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
    /// Bursts when its time is over.
    Rocket,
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
    offset: Vec2,
    dice: u32,
    /// The seconds of the fiesta that are over, while there is one.
    fiesta: Option<f32>,
    area: Rect,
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
            offset: Vec2::ZERO,
            dice: 0x9E37_79B9,
            fiesta: None,
            area: Rect::ZERO,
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

    fn add(&mut self, p: Particle) {
        if self.particles.len() < MOST {
            self.particles.push(p);
        }
    }

    /// Squares thrown from `at`: `up` points a second, and to all sides.
    fn throw(&mut self, n: usize, at: Pos2, up: f32, wide: f32, colours: &[Color32]) {
        for _ in 0..n {
            let speed = vec2(self.any(-wide, wide), -self.any(up * 0.3, up));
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

    fn rockets(&mut self, n: u32, area: Rect) {
        for _ in 0..n {
            let life = self.any(0.45, 0.8);
            let high = area.height() * self.any(0.45, 0.8);
            let x = area.left() + area.width() * self.any(0.15, 0.85);
            let p = Particle {
                look: Look::Rocket,
                at: pos2(x, area.bottom()),
                speed: vec2(self.any(-40.0, 40.0), -high / life),
                falls: 0.0,
                drag: 0.0,
                size: 5.0,
                colour: self.one_of(&BRIGHT),
                age: 0.0,
                life,
            };
            self.add(p);
        }
    }

    /// Rockets that open like a fan from the middle of the lower edge.
    fn fan(&mut self, n: u32) {
        let area = self.area;
        for i in 0..n {
            let side = (i as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let from = area.center_bottom();
            let high = 0.8 - 0.3 * side * side + self.any(-0.06, 0.06);
            let to = from + vec2(side * area.width() * 0.44, -area.height() * high);
            let life = self.any(0.6, 0.75);
            let p = Particle {
                look: Look::Rocket,
                at: from,
                speed: (to - from) / life,
                falls: 0.0,
                drag: 0.0,
                size: 5.0,
                colour: BRIGHT[i as usize % BRIGHT.len()],
                age: 0.0,
                life,
            };
            self.add(p);
        }
    }

    fn ribbons(&mut self) {
        let area = self.area;
        for n in 0..14 {
            let left = n % 2 == 0;
            let (from, side) = if left {
                (area.left_bottom(), 1.0)
            } else {
                (area.right_bottom(), -1.0)
            };
            let across = side * area.width() * self.any(0.3, 1.3);
            let p = Particle {
                look: Look::Ribbon,
                at: from,
                speed: vec2(across, -area.height() * self.any(1.4, 2.4)),
                falls: 380.0,
                drag: 1.4,
                size: self.any(4.0, 6.0),
                colour: BRIGHT[n % BRIGHT.len()],
                age: 0.0,
                life: self.any(2.2, 3.2),
            };
            self.add(p);
        }
    }

    /// The next `dt` seconds of the fiesta.
    fn party(&mut self, dt: f32) {
        let Some(from) = self.fiesta else {
            return;
        };
        let to = from + dt;
        for (at, n) in VOLLEYS {
            if (from..to).contains(&at) {
                self.fan(n);
            }
        }
        if from == 0.0 {
            self.confetti(self.area);
            self.ribbons();
        }
        self.fiesta = (to < FIESTA).then_some(to);
    }

    /// The garland along the upper edge: it comes down as the fiesta opens,
    /// and goes up at its end.
    fn garland(&self, m: &mut Mesh, over: f32) {
        let ease = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
        let down = ease(over / 0.6).min(ease((FIESTA - over) / 0.6));
        let area = self.area;
        let top = area.top() - 60.0 * (1.0 - down);
        let bows = (area.width() / 320.0).round().max(1.0);
        let flags = 8.0 * bows;
        let step = area.width() / flags;
        let cord = |n: f32| {
            let t = (n / 8.0).fract();
            pos2(area.left() + n * step, top + 72.0 * t * (1.0 - t))
        };
        for n in 0..flags as usize {
            let (a, b) = (cord(n as f32), cord(n as f32 + 1.0));
            let colour = BRIGHT[n % BRIGHT.len()];
            let sway = (over * 5.0 + n as f32).sin() * 3.0;
            let (l, r) = (a.lerp(b, 0.12), a.lerp(b, 0.88));
            let tip = a.lerp(b, 0.5) + vec2(sway, step * 0.75);
            let first = m.vertices.len() as u32;
            for corner in [l, r, tip] {
                m.colored_vertex(corner, colour);
            }
            m.add_triangle(first, first + 1, first + 2);
            let along = (b - a) * 0.5;
            let grey = Color32::from_gray(0x80);
            quad(m, a.lerp(b, 0.5), along, vec2(0.0, 0.75), grey);
        }
    }

    fn burst(&mut self, at: Pos2, colour: Color32) {
        let other = self.one_of(&BRIGHT);
        for n in 0..90 {
            let angle = self.any(0.0, std::f32::consts::TAU);
            let speed = Vec2::angled(angle) * self.any(70.0, 480.0);
            let p = Particle {
                look: Look::Streak,
                at,
                speed,
                falls: 130.0,
                drag: 1.9,
                size: 2.8,
                colour: if n % 3 == 0 { other } else { colour },
                age: 0.0,
                life: self.any(0.7, 1.3),
            };
            self.add(p);
        }
    }

    fn confetti(&mut self, area: Rect) {
        // from both lower corners
        for n in 0..110 {
            let left = n % 2 == 0;
            let side = if left { 1.0 } else { -1.0 };
            let from = if left {
                area.left_bottom()
            } else {
                area.right_bottom()
            };
            let across = side * area.width() * self.any(0.1, 1.0);
            let p = Particle {
                look: Look::Bit {
                    turn: self.any(-9.0, 9.0),
                },
                at: from,
                speed: vec2(across, -area.height() * self.any(0.8, 2.1)),
                falls: 420.0,
                drag: 1.3,
                size: self.any(5.0, 8.0),
                colour: self.one_of(&BRIGHT),
                age: 0.0,
                life: self.any(1.2, 2.2),
            };
            self.add(p);
        }
    }

    /// What happened since the last step sets the effects off.
    fn set_off(&mut self, o: Options, caret: Option<Rect>, area: Rect) {
        self.area = area;
        for what in std::mem::take(&mut self.pending) {
            if what == Happened::Saved {
                if o.has(Effect::Confetti) {
                    self.confetti(area);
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
                self.rockets((1 + self.combo / ROCKET).min(5), area);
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

    /// Moves everything on by `dt` seconds.
    fn step(&mut self, dt: f32) {
        self.party(dt);
        let mut done = Vec::new();
        self.particles.retain_mut(|p| {
            p.age += dt;
            p.speed *= 1.0 - (p.drag * dt).min(1.0);
            p.speed.y += p.falls * dt;
            p.at += p.speed * dt;
            let there = p.age < p.life;
            if !there && p.look == Look::Rocket {
                done.push((p.at, p.colour));
            }
            there
        });
        for (at, colour) in done {
            self.burst(at, colour);
        }
        self.shake *= (-9.0 * dt).exp();
        if self.shake < 0.4 {
            self.shake = 0.0;
        }
        let angle = self.any(0.0, std::f32::consts::TAU);
        self.offset = Vec2::angled(angle) * self.shake;
    }

    fn flames(&mut self, caret: Rect) {
        let n = 1 + (self.combo > 40) as usize + (self.combo > 80) as usize;
        for _ in 0..n {
            let p = Particle {
                look: Look::Glow,
                at: pos2(caret.center().x + self.any(-5.0, 5.0), caret.bottom()),
                speed: vec2(self.any(-12.0, 12.0), -self.any(40.0, 100.0)),
                falls: 0.0,
                drag: 0.0,
                size: self.any(5.0, 9.0),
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
        if let Some(over) = self.fiesta {
            self.garland(&mut m, over);
        }
        for p in &self.particles {
            let left = (1.0 - p.age / p.life).clamp(0.0, 1.0);
            // solid for the first half
            let colour = p.colour.gamma_multiply((left * 2.0).min(1.0));
            match p.look {
                Look::Bit { turn } => {
                    // it flutters: one side seems to turn away
                    let along = Vec2::angled(turn * p.age) * p.size * 0.5;
                    let flat = 0.45 + 0.55 * (turn * p.age * 0.7).cos().abs();
                    quad(&mut m, p.at, along, along.rot90() * flat, colour);
                }
                Look::Streak | Look::Rocket => {
                    let along = p.speed * if p.look == Look::Rocket { 0.02 } else { 0.035 };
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
                    // each piece is where the ribbon was a moment before
                    let back = -p.speed.normalized() * 6.0 + vec2(0.0, -1.5);
                    let side = back.normalized().rot90();
                    let place = |n: usize| {
                        let wave = (p.age * 9.0 - n as f32 * 0.9).sin() * 6.0;
                        p.at + back * n as f32 + side * wave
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

// ----- in the editor --------------------------------------------------------

/// After the text is drawn, as the shapes from the one numbered `first` on:
/// notes what was typed, moves the effects on and draws them. `caret` is
/// where the caret is, if it is in sight. `may_move`: not only the counter.
pub fn show(
    state: &mut Option<Box<State>>,
    o: Options,
    painter: &Painter,
    doc: &Document,
    caret: Option<Rect>,
    first: usize,
    may_move: bool,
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

    // the opening, seen from its start
    if focused && may_move && OPENING.swap(false, Ordering::Relaxed) && o.has(Effect::Fiesta) {
        s.pending.push(Happened::Fiesta);
    }

    // ---- the effects move on, but not in the frame of a key
    let since = now - s.stepped;
    let hold = typed && since < HELD;
    if !hold {
        s.stepped = now;
        // a long pause is not made up for
        let dt = (since as f32).clamp(0.0, 0.05);
        if now - s.typed > COMBO {
            s.combo = 0;
        }
        if focused {
            s.set_off(o, caret, area);
        }
        if focused && may_move {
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
        counter(painter, area, s.combo, left);
    }

    // ---- the next frame
    let moving =
        !s.particles.is_empty() || s.fiesta.is_some() || s.shake > 0.0 || s.offset != Vec2::ZERO;
    if !focused {
        return;
    }
    if hold || moving || !s.pending.is_empty() {
        ctx.request_repaint_after_secs(FRAME);
    } else if counts {
        ctx.request_repaint_after_secs(SLOW);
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

    /// However much is typed there is an end to the particles, and all of
    /// them go.
    #[test]
    fn never_too_many_and_none_for_ever() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0));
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
            s.set_off(o, Some(caret), area);
            s.flames(caret);
            s.step(FRAME);
            assert!(s.particles.len() <= MOST);
            assert!(s.offset.length() <= 6.5);
            let m = s.draw();
            assert!(m.is_valid() && m.vertices.iter().all(|v| v.pos.is_finite()));
        }
        for _ in 0..400 {
            s.step(FRAME);
        }
        assert!(s.particles.is_empty() && s.offset == Vec2::ZERO);
        assert!(s.draw().is_empty());
    }
}
