//! Preferences > Graphics > Frame Rate: how often the window is drawn.
//!
//! - *Always variable*, the default: only when something changes.
//! - *Automatic*: the same, but 60 times a second while Power Mode Effects or
//!   the Pixel Cats are on, so that they move evenly.
//! - *Always constant*: 60 times a second, as often as the computer can, or as
//!   often as the first slider says.
//!
//! The second slider is the most there is while another program's window is in
//! front, whatever the first setting is. There is no steady rate then.
//!
//! The frames of a steady rate come at even times from the event loop
//! ([`eframe::Pace`]), not from what the parts of the window ask for. A key
//! does not wait for the next one of them: it gets a frame of its own.

use crate::app::App;
use crate::dialog::DialogState;
use egui::{pos2, vec2, Align2, Color32, Context, Painter, Pos2, Rect, Sense, Ui, UiBuilder};
use nex_rc::{Control, Dialog};
use std::cell::Cell;
use std::time::Duration;
use web_time::Instant;

const PAGE: &str = crate::gpu::PAGE;
const GROUP: &str = "IDC_FRAMERATE_GB_STATIC";
pub const SETTING: &str = "IDC_FRAMERATE_COMBO";
/// The rate of [`Rate::Custom`], and the limit in the background.
pub const CUSTOM: &str = "IDC_FRAMERATE_CUSTOM_SLIDER";
pub const BACKGROUND: &str = "IDC_FRAMERATE_BACKGROUND_SLIDER";
pub const COUNTER: &str = "IDC_CHECK_FPSCOUNTER";
pub const CUSTOM_VALUE: &str = "IDC_FRAMERATE_CUSTOM_VALUE";
pub const BACKGROUND_VALUE: &str = "IDC_FRAMERATE_BACKGROUND_VALUE";

pub const MODES: [&str; 5] = [
    "Automatic",
    "Always variable (Power Saving)",
    "Always constant 60 (Performance)",
    "Always constant Unlimited (Power Drain)",
    "Always constant (Customizable)",
];
/// The places of some in the list. A new installation has *Always variable*.
pub const VARIABLE: usize = 1;
pub const CONSTANT: usize = 2;
pub const CUSTOMIZABLE: usize = 4;
/// Their names in `settings.json`.
pub const NAMES: &[&str] = &["automatic", "variable", "60", "unlimited", "custom"];

/// Where the sliders latch, as `settings.json` calls it: every 5 up to 60,
/// every 15 up to 120, then in steps that grow. They are kept as the place in
/// this list, so that all are as far from each other on the slider.
pub const STEPS: &[&str] = &[
    "5",
    "10",
    "15",
    "20",
    "25",
    "30",
    "35",
    "40",
    "45",
    "50",
    "55",
    "60",
    "75",
    "90",
    "105",
    "120",
    "150",
    "200",
    "300",
    "unlimited",
];
/// 60 in it: where both sliders are at first.
const SIXTY: usize = 11;

/// Seconds without the mouse and the keys after which *Automatic* no longer
/// draws at a steady rate: the cats sleep then.
const AWAY: f64 = crate::pixel_cats::AWAY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rate {
    Automatic,
    Variable,
    Sixty,
    Unlimited,
    Custom,
}

fn rate(d: &DialogState) -> Rate {
    match crate::prefs::choice(d, SETTING) {
        1 => Rate::Variable,
        2 => Rate::Sixty,
        3 => Rate::Unlimited,
        4 => Rate::Custom,
        _ => Rate::Automatic,
    }
}

/// The frames in a second of a slider; none: unlimited.
fn of_slider(d: &DialogState, id: &str) -> Option<u32> {
    fps(d.sliders.get(id).copied().unwrap_or(SIXTY as f32))
}

/// The same for the place of its handle.
fn fps(place: f32) -> Option<u32> {
    let at = place.round() as usize;
    STEPS[at.min(STEPS.len() - 1)].parse().ok()
}

/// What stands beside a slider.
fn said(fps: Option<u32>, before: &str) -> String {
    match fps {
        Some(fps) => format!("{}{fps} FPS", crate::native_lang::ui(before)),
        None => crate::native_lang::ui("Unlimited").into_owned(),
    }
}

// ----- what is drawn when ---------------------------------------------------

/// How often the window is drawn now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pace {
    Variable,
    AtMost(u32),
    Constant(u32),
    Unlimited,
}

/// What there is to know about the moment.
#[derive(Debug, Clone, Copy)]
struct Now {
    /// Power Mode Effects or the Pixel Cats are on.
    effects: bool,
    /// The editor's window is in front, or another one of NotepadEX.
    editor: bool,
    any: bool,
    /// Nobody touched the mouse or the keys for long.
    away: bool,
}

fn pace(d: &DialogState, now: Now) -> Pace {
    if !now.any {
        return of_slider(d, BACKGROUND).map_or(Pace::Variable, Pace::AtMost);
    }
    match rate(d) {
        Rate::Automatic if now.effects && now.editor && !now.away => Pace::Constant(60),
        Rate::Automatic | Rate::Variable => Pace::Variable,
        Rate::Sixty => Pace::Constant(60),
        Rate::Unlimited => Pace::Unlimited,
        Rate::Custom => of_slider(d, CUSTOM).map_or(Pace::Unlimited, Pace::Constant),
    }
}

fn every(fps: u32) -> Duration {
    Duration::from_secs(1) / fps
}

#[derive(Default)]
pub struct State {
    /// When there was any input last.
    used: f64,
    /// Whether the effects or the cats were on in the frame before.
    effects: Option<bool>,
    /// The user was told what they cost.
    pub told: bool,
}

thread_local! {
    /// When the frame that is drawn began.
    static BEGAN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Asks for a frame `seconds` after this one began. egui counts from now, so
/// that the time a frame takes would come on top of every wait.
pub fn again(ctx: &Context, seconds: f32) {
    let gone = BEGAN.get().map_or(0.0, |t| t.elapsed().as_secs_f32());
    // (never at once: egui would draw two)
    ctx.request_repaint_after_secs((seconds - gone).max(0.001));
}

/// Every frame of the main window.
pub fn frame(app: &mut App, ctx: &Context) {
    BEGAN.set(Some(Instant::now()));
    let on = |a: &App| a.settings.power.on || a.settings.cats.look != crate::pixel_cats::Look::Off;
    let effects = on(app);
    if app.frame_rate.effects.replace(effects) == Some(false) && effects {
        tell(app);
    }
    let (time, input, editor, any) = ctx.input(|i| {
        let any = i.raw.viewports.values().any(|v| v.focused == Some(true));
        (i.time, !i.events.is_empty(), i.focused, any || i.focused)
    });
    if input {
        app.frame_rate.used = time;
    }
    let now = Now {
        // (the cats are not there in Zen Mode and the like)
        effects: app.settings.power.on || (effects && !app.modes.bare()),
        editor,
        any,
        away: time - app.frame_rate.used > AWAY,
    };
    let pace = pace(app.dialogs.preference_page(PAGE), now);
    #[cfg(not(target_arch = "wasm32"))]
    eframe::set_pace(match pace {
        Pace::Variable => eframe::Pace::Variable,
        Pace::AtMost(fps) => eframe::Pace::AtMost(every(fps)),
        Pace::Constant(fps) => eframe::Pace::Constant(every(fps)),
        Pace::Unlimited => eframe::Pace::Unlimited,
    });
    // a browser draws no faster than the screen
    #[cfg(target_arch = "wasm32")]
    match pace {
        Pace::Variable | Pace::AtMost(_) => {}
        Pace::Constant(fps) if fps < 60 => ctx.request_repaint_after(every(fps)),
        Pace::Constant(_) | Pace::Unlimited => ctx.request_repaint(),
    }
}

/// The first time one of them is turned on.
fn tell(app: &mut App) {
    if std::mem::replace(&mut app.frame_rate.told, true) {
        return;
    }
    let steady = rate(app.dialogs.preference_page(PAGE)) == Rate::Automatic;
    let why = if steady {
        "While they are on, NotepadEX draws its window 60 times a second as long as it is in \
         front, and not only when something changes. "
    } else {
        ""
    };
    app.dialogs.message(
        "Power Mode Effects and Pixel Cats",
        format!(
            "These may use more power, and a battery may not last as long.\n\n{why}How often \
             the window is drawn can be changed in Settings > Preferences > Graphics > Frame Rate."
        ),
    );
}

// ----- the page -------------------------------------------------------------

pub fn defaults(title: &str, d: &mut DialogState) {
    if title != PAGE {
        return;
    }
    d.set_items(SETTING, &MODES);
    d.selected.insert(SETTING.into(), VARIABLE);
    for id in [CUSTOM, BACKGROUND] {
        d.sliders.insert(id.into(), SIXTY as f32);
    }
}

/// The page on a phone, `width` dialog units wide: the list of what can draw
/// stays where it is, and the controls below it are put below each other.
pub fn arrange_page(ctx: &Context, page: &Dialog, state: &DialogState, width: i32) -> Dialog {
    let first = page.controls.iter().position(|c| c.id_name == GROUP);
    let (above, below) = page.controls.split_at(first.unwrap_or(page.controls.len()));
    let is_below = |c: &Control| below.iter().any(|b| b.id_name == c.id_name);
    // (it leaves room at the sides, which the page has already)
    let edge = crate::narrow::EDGE;
    let mut out = crate::narrow::arrange(ctx, page, state, &is_below, width + 2 * edge);
    out.w = width;
    for (n, c) in out.controls.iter_mut().enumerate() {
        match above.get(n) {
            Some(old) => c.w = crate::gpu::width(old, Some(width)),
            None => c.x -= edge,
        }
    }
    out
}

/// Before each frame of the page.
pub fn sync_page(d: &mut DialogState) {
    for (id, text, before) in [
        (CUSTOM, CUSTOM_VALUE, ""),
        (BACKGROUND, BACKGROUND_VALUE, "at most "),
    ] {
        d.set_text(text, said(of_slider(d, id), before));
    }
    let custom = rate(d) == Rate::Custom;
    crate::prefs::grey(d, CUSTOM, !custom);
}

/// How many places a slider with latches has; none: it moves freely.
pub fn latches(id: &str) -> Option<usize> {
    matches!(id, CUSTOM | BACKGROUND).then_some(STEPS.len())
}

/// The marks of the latches below the rail of a slider that was drawn at `r`.
pub fn marks(painter: &Painter, r: Rect, value: f32, colour: Color32, accent: Color32) {
    // where egui has the handle: its middle never leaves the rail
    let inset = r.height() / 2.5;
    let rail = r.x_range().shrink(inset);
    let last = STEPS.len() - 1;
    for n in 0..=last {
        let x = egui::lerp(rail.min..=rail.max, n as f32 / last as f32);
        let long = n == SIXTY || n == 0 || n == last;
        let top = r.bottom() + 1.0;
        let colour = if n as f32 == value { accent } else { colour };
        let to = top + if long { 5.0 } else { 3.0 };
        painter.vline(x, top..=to, (1.0, colour));
    }
}

// ----- in the setup ---------------------------------------------------------

/// What the setup ([`crate::setup`]) asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chosen {
    /// A place in [`MODES`]. The setup does not offer all of them.
    pub mode: usize,
    /// The places of the sliders' handles.
    pub custom: f32,
    pub background: f32,
}

impl Chosen {
    /// What is in use now.
    pub fn now(app: &App) -> Chosen {
        let d = app.dialogs.preference_page(PAGE);
        let slider = |id: &str| d.sliders.get(id).copied().unwrap_or(SIXTY as f32);
        Chosen {
            mode: crate::prefs::choice(d, SETTING),
            custom: slider(CUSTOM),
            background: slider(BACKGROUND),
        }
    }

    pub fn choose(self, app: &mut App) {
        let d = app.dialogs.preference_page_mut(PAGE);
        d.selected.insert(SETTING.into(), self.mode);
        d.sliders.insert(CUSTOM.into(), self.custom);
        d.sliders.insert(BACKGROUND.into(), self.background);
    }

    /// Both sliders, below each other, as wide as `ui`.
    pub fn sliders(&mut self, ui: &mut Ui) {
        let custom = self.mode == CUSTOMIZABLE;
        ui.add_enabled_ui(custom, |ui| {
            slider(ui, "Customizable rate:", "", &mut self.custom);
        });
        let name = "In the background:";
        slider(ui, name, "at most ", &mut self.background);
    }
}

/// A slider with its name before it and its rate behind it. Where there is
/// little room the name is above it.
fn slider(ui: &mut Ui, name: &str, before: &str, value: &mut f32) {
    const NAME: f32 = 130.0;
    const RATE: f32 = 100.0;
    const HEIGHT: f32 = 26.0;
    let above = ui.available_width() < 400.0;
    if above {
        ui.label(name);
    }
    let size = vec2(ui.available_width(), HEIGHT);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let font = crate::dialog::font();
    let colour = ui.visuals().text_color();
    // (fainter when it is disabled)
    let p = ui.painter().clone();
    let mut rail = r.with_max_x(r.right() - RATE);
    if !above {
        rail.min.x += NAME;
    }
    let resp = ui
        .scope_builder(UiBuilder::new().max_rect(rail), |ui| {
            ui.spacing_mut().slider_width = rail.width();
            ui.spacing_mut().interact_size.y = 18.0;
            let range = 0.0..=(STEPS.len() - 1) as f32;
            let slider = egui::Slider::new(&mut *value, range).step_by(1.0);
            crate::theme::slider(ui, slider.show_value(false))
        })
        .inner;
    let v = ui.visuals();
    let edge = v.widgets.inactive.bg_stroke.color;
    marks(&p, resp.rect, *value, edge, crate::dialog::accent(v));
    let rate = said(fps(*value), before);
    // screen readers: a slider has no text of its own
    let (enabled, told) = (ui.is_enabled(), format!("{name} {rate}"));
    resp.widget_info(|| egui::WidgetInfo::slider(enabled, f64::from(*value), &told));
    let y = resp.rect.center().y;
    if !above {
        let at = pos2(r.left(), y);
        p.text(
            at,
            Align2::LEFT_CENTER,
            crate::native_lang::ui(name),
            font.clone(),
            colour,
        );
    }
    let at = pos2(rail.right() + 14.0, y);
    p.text(at, Align2::LEFT_CENTER, rate, font, colour);
}

// ----- the counter ----------------------------------------------------------

/// Whether the editor shows how many frames there are in a second.
pub fn counts(app: &App) -> bool {
    app.dialogs.preference_page(PAGE).checked(COUNTER)
}

/// How high it is.
pub const COUNTER_HEIGHT: f32 = 20.0;

/// In the top right corner of the text.
pub fn counter(painter: &Painter, corner: Pos2, text: Color32, behind: Color32) {
    let (fps, moving) = crate::gpu::frames_in_a_second(painter.ctx());
    let font = egui::FontId::proportional(12.0);
    let galley = painter.layout_no_wrap(format!("{fps} FPS"), font, text);
    let size = galley.size() + egui::vec2(10.0, 4.0);
    let r = Align2::RIGHT_TOP.anchor_size(corner + egui::vec2(-4.0, 3.0), size);
    painter.rect_filled(r, 3.0, behind.gamma_multiply(0.85));
    painter.galley(pos2(r.left() + 5.0, r.top() + 2.0), galley, text);
    // the last ones are over once nothing moves: that is one frame more
    if moving {
        painter
            .ctx()
            .request_repaint_after(Duration::from_millis(1100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> DialogState {
        let mut d = DialogState::default();
        defaults(PAGE, &mut d);
        d
    }

    const FRONT: Now = Now {
        effects: false,
        editor: true,
        any: true,
        away: false,
    };

    /// Nothing is drawn at a steady rate unless the user chooses it.
    #[test]
    fn variable_at_first() {
        let d = page();
        assert_eq!(rate(&d), Rate::Variable);
        for effects in [false, true] {
            assert_eq!(pace(&d, Now { effects, ..FRONT }), Pace::Variable);
        }
    }

    #[test]
    fn steady_only_while_something_moves() {
        let mut d = page();
        d.selected.insert(SETTING.into(), 0);
        assert_eq!(pace(&d, FRONT), Pace::Variable);
        let effects = Now {
            effects: true,
            ..FRONT
        };
        assert_eq!(pace(&d, effects), Pace::Constant(60));
        // nobody is there, or a dialog is in front
        for still in [
            Now {
                away: true,
                ..effects
            },
            Now {
                editor: false,
                ..effects
            },
        ] {
            assert_eq!(pace(&d, still), Pace::Variable);
        }
    }

    #[test]
    fn what_is_chosen_holds_with_and_without_effects() {
        let mut d = page();
        d.sliders.insert(CUSTOM.into(), 0.0);
        for (n, wanted) in [
            (1, Pace::Variable),
            (2, Pace::Constant(60)),
            (3, Pace::Unlimited),
            (4, Pace::Constant(5)),
        ] {
            d.selected.insert(SETTING.into(), n);
            for effects in [false, true] {
                assert_eq!(pace(&d, Now { effects, ..FRONT }), wanted);
            }
            // another program is in front
            let behind = Now {
                editor: false,
                any: false,
                ..FRONT
            };
            assert_eq!(pace(&d, behind), Pace::AtMost(60));
        }
        d.sliders.insert(CUSTOM.into(), 19.0);
        assert_eq!(pace(&d, FRONT), Pace::Unlimited);
        d.sliders.insert(BACKGROUND.into(), 19.0);
        let behind = Now {
            editor: false,
            any: false,
            ..FRONT
        };
        assert_eq!(pace(&d, behind), Pace::Variable);
    }

    #[test]
    fn the_latches() {
        assert_eq!(MODES.len(), NAMES.len());
        assert_eq!(STEPS[SIXTY], "60");
        let fps: Vec<u32> = STEPS.iter().filter_map(|s| s.parse().ok()).collect();
        assert_eq!(fps.len(), STEPS.len() - 1);
        assert_eq!((fps[0], fps[fps.len() - 1]), (5, 300));
        let steps: Vec<u32> = fps.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(steps[..SIXTY].iter().all(|s| *s == 5));
        assert!(steps[SIXTY..SIXTY + 4].iter().all(|s| *s == 15));
        assert!(steps[SIXTY + 4..].windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn the_page_says_the_rates() {
        let mut d = page();
        sync_page(&mut d);
        assert_eq!(d.text(CUSTOM_VALUE), "60 FPS");
        assert_eq!(d.text(BACKGROUND_VALUE), "at most 60 FPS");
        assert!(d.checked(&format!("{CUSTOM}#disabled")));
        d.selected.insert(SETTING.into(), 4);
        d.sliders.insert(CUSTOM.into(), 19.0);
        sync_page(&mut d);
        assert_eq!(d.text(CUSTOM_VALUE), "Unlimited");
        assert!(!d.checked(&format!("{CUSTOM}#disabled")));
    }
}
