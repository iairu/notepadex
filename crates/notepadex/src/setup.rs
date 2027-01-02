//! The setup inside NotepadEX: which editor's hotkeys to use, and which
//! editor's look Preferences should have, what NotepadEX draws with and how
//! often. It opens by itself the first time NotepadEX starts, before there is a `config.xml`, and with Settings >
//! Setup... later on. Notepad++'s are chosen until something else is.

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, UiBuilder};

use crate::app::App;
use crate::dialog;
use crate::frame_rate;
use crate::keymap::{self, Preset};
use crate::prefs_styles::Style;
use crate::profiles::import::{Found, Kind};

pub const TITLE: &str = "Setup...";
pub const CMD_SETUP: i32 = 913_141;

const WINDOW: &str = "NotepadEX setup";
const PAD: f32 = 28.0;
const GAP: f32 = 12.0;
/// How small the window can be made: a card, and the button below it.
const SMALLEST: egui::Vec2 = vec2(280.0, 240.0);

/// What the hotkeys can be like: a preset's, or Vim's: Vim mode in the
/// editor, with Notepad++'s keys for the commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hotkeys {
    Keys(Preset),
    Vim,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Hotkeys::Keys(Preset::default())
    }
}

impl Hotkeys {
    /// Those in use now. Vim mode may be on with any preset's keys.
    fn now(app: &App) -> Hotkeys {
        if crate::vim::enabled(app) {
            Hotkeys::Vim
        } else {
            Hotkeys::Keys(keymap::chosen(app))
        }
    }
    fn name(self) -> &'static str {
        match self {
            Hotkeys::Keys(p) => p.name(),
            Hotkeys::Vim => "Vim",
        }
    }
    /// The preset with the commands' keys.
    fn preset(self) -> Preset {
        match self {
            Hotkeys::Keys(p) => p,
            Hotkeys::Vim => Preset::NotepadPlusPlus,
        }
    }
    fn choose(self, app: &mut App) {
        // applying a preset puts its keys over those of the Shortcut Mapper:
        // only when another is wanted
        if self.preset() != keymap::chosen(app) {
            keymap::choose(app, self.preset());
        }
        keymap::set_vim(app, self == Hotkeys::Vim);
    }
}

/// Some of Vim's keys, for its card.
const VIM_EXAMPLES: [(&str, &str); 3] = [
    ("Normal mode", "Esc"),
    ("Delete a line", "dd"),
    ("Save the file", ":w"),
];

#[derive(Default)]
pub struct State {
    /// It was there once: it does not open by itself again.
    pub done: bool,
    open: bool,
    first: bool,
    hotkeys: Hotkeys,
    look: Style,
    rate: frame_rate::Chosen,
    /// How large it opened, once the screen was known: asked for as long as
    /// it stays open, so that a change of the screen does not undo what the
    /// user made of it.
    opened: Option<egui::Vec2>,
    /// What the presets do with some commands.
    examples: Vec<Vec<(&'static str, String)>>,
    /// The search for the settings of other editors, while it goes on.
    search: Option<std::sync::mpsc::Receiver<Others>>,
    others: Others,
}

/// The settings of other editors on this computer.
type Others = Vec<(Kind, Vec<Found>)>;

pub fn handles(id: i32) -> bool {
    id == CMD_SETUP
}

pub fn run(app: &mut App, ctx: &egui::Context, _id: i32) {
    open(app, ctx);
}

pub fn palette_entries() -> Vec<(String, i32)> {
    vec![("Settings: Setup".to_string(), CMD_SETUP)]
}

/// Opens it, with what is in use now chosen.
pub fn open(app: &mut App, ctx: &egui::Context) {
    let hotkeys = Hotkeys::now(app);
    let look = app.prefs_style.style;
    let rate = frame_rate::Chosen::now(app);
    let st = &mut app.setup;
    st.hotkeys = hotkeys;
    st.look = look;
    st.rate = rate;
    st.open = true;
    st.first = false;
    st.opened = None;
    if st.examples.is_empty() {
        st.examples = (0..keymap::PRESETS.len())
            .map(|i| keymap::examples(Preset::from_index(i)))
            .collect();
    }
    look_for_others(st, ctx);
}

/// Looks for the settings of Notepad++ and VS Code, which the import can take
/// over. On a thread of its own: their folders may be on a slow drive.
#[cfg(not(target_arch = "wasm32"))]
fn look_for_others(st: &mut State, ctx: &egui::Context) {
    use crate::profiles::{npp, vscode};
    let (send, receive) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut others = vec![(Kind::Npp, npp::find()), (Kind::VsCode, vscode::find())];
        others.retain(|(_, found)| !found.is_empty());
        let _ = send.send(others);
        ctx.request_repaint();
    });
    st.others.clear();
    st.search = Some(receive);
}

/// The web app cannot see them.
#[cfg(target_arch = "wasm32")]
fn look_for_others(_: &mut State, _: &egui::Context) {}

/// NotepadEX starts for the first time. Not in the web app, where it is
/// often a visit to one shared document, and not while it is being tested
/// or measured, or takes pictures of itself.
pub fn first_start(app: &mut App, ctx: &egui::Context) {
    #[cfg(test)]
    if crate::uitest::running() && std::env::var_os("NOTEPADEX_SETUP").is_none() {
        return;
    }
    let hooks = [
        "NOTEPADEX_COMMANDS",
        "NOTEPADEX_SCREENSHOT",
        "NOTEPADEX_BENCH",
    ];
    let hooked = hooks.iter().any(|h| std::env::var_os(h).is_some());
    if crate::platform::IS_WEB || app.setup.done || hooked {
        return;
    }
    open(app, ctx);
    app.setup.first = true;
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.setup.open {
        return;
    }
    let native = crate::os_window::native(ctx);
    let style = ctx.global_style();
    let frame = if native {
        egui::Frame::NONE.fill(style.visuals.window_fill)
    } else {
        egui::Frame::window(&style).inner_margin(0.0)
    };
    // all of it at once where the screen has room for that; where it has
    // not, the choices scroll above the button
    let wanted = vec2(860.0, if native { 1040.0 } else { 640.0 });
    let room = crate::os_window::room(ctx);
    let fit = |room| wanted.min(room).max(SMALLEST).floor();
    if app.setup.opened.is_none() {
        app.setup.opened = room.map(fit);
    }
    let size = app.setup.opened.unwrap_or(fit(vec2(860.0, 640.0)));
    let mut open = true;
    let mut done = false;
    // the editor whose settings are to come over
    let mut bring = None;
    if let Some(others) = app.setup.search.as_ref().and_then(|s| s.try_recv().ok()) {
        app.setup.others = others;
        app.setup.search = None;
    }
    let now = Hotkeys::now(app);
    let preset = keymap::chosen(app);
    let (st, gpu) = (&mut app.setup, &mut app.gpu);
    let title = if st.first {
        "Welcome to NotepadEX"
    } else {
        "Setup"
    };
    let mut spec = crate::os_window::Spec::new(WINDOW, crate::native_lang::title(title), size);
    spec.modal = true;
    spec.resizable = true;
    spec.min_size = SMALLEST;
    let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        dialog::apply_dialog_style(ui);
        // what the user or the system made of the window: the button is at
        // the bottom of that
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, Sense::hover());
        let (body, foot) = rect.split_top_bottom_at_y(rect.bottom() - 56.0);
        let mut inner = ui.new_child(UiBuilder::new().max_rect(body).id_salt("choices"));
        inner.set_clip_rect(body.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(&mut inner, |ui| {
                choices(ui, st, now, preset, gpu, &mut bring)
            });
        done = footer(ui, foot, st);
    });
    // what is chosen here counts for the profile in use, and the import makes
    // another one
    done |= bring.is_some();
    if done {
        let (hotkeys, look, rate) = (st.hotkeys, st.look, st.rate);
        if hotkeys != now {
            hotkeys.choose(app);
        }
        app.prefs_style.style = look;
        rate.choose(app);
        app.gpu.done();
    }
    if done || shown.escape || !open {
        app.setup.open = false;
        app.setup.done = true;
        app.tab().view.focus = true;
        ctx.request_repaint();
        let others = std::mem::take(&mut app.setup.others);
        app.setup.search = None;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((kind, found)) = others.into_iter().find(|(k, _)| Some(*k) == bring) {
            crate::profiles::import::open_found(app, ctx, kind, found);
        }
        #[cfg(target_arch = "wasm32")]
        drop(others);
    }
}

fn font(scale: f32) -> FontId {
    let f = dialog::font();
    FontId::new((f.size * scale * 2.0).round() / 2.0, f.family)
}

fn muted(ui: &Ui) -> Color32 {
    let v = ui.visuals();
    v.text_color().lerp_to_gamma(v.window_fill, 0.3)
}

/// A line of text over the whole width, wrapped; `gap` below it.
fn text(ui: &mut Ui, text: &str, scale: f32, colour: Color32, gap: f32) {
    let width = ui.available_width() - 2.0 * PAD;
    let g = ui.painter().layout(
        crate::native_lang::ui(text).into_owned(),
        font(scale),
        colour,
        width,
    );
    let size = vec2(ui.available_width(), g.size().y + gap);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let at = Rect::from_min_size(r.min + vec2(PAD, 0.0), g.size());
    crate::a11y::label(ui, ui.scope_id().with(text), at, text);
    ui.painter().galley(at.min, g, colour);
}

/// `now` and `preset`: the hotkeys in use, and the preset with the commands'
/// keys.
fn choices(
    ui: &mut Ui,
    st: &mut State,
    now: Hotkeys,
    preset: Preset,
    gpu: &mut crate::gpu::State,
    bring: &mut Option<Kind>,
) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let strong = ui.visuals().strong_text_color();
    let soft = muted(ui);
    ui.add_space(22.0);
    text(ui, "Make yourself at home", 1.75, strong, 4.0);
    let intro = "Coming from another editor? Keep what your fingers and eyes know. \
                 You can change all of it at any time with Settings > Setup.";
    text(ui, intro, 1.05, soft, 18.0);

    if !st.others.is_empty() {
        text(ui, "Bring your settings along", 1.3, strong, 3.0);
        let what = "They were found on this computer and become a profile here. \
                    The other editor keeps its own.";
        text(ui, what, 1.0, soft, 9.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(PAD);
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.spacing_mut().button_padding.x = 14.0;
            for (kind, _) in &st.others {
                let button = egui::Button::new(format!("{}...", kind.title()));
                if ui.add(button.min_size(vec2(0.0, 28.0))).clicked() {
                    *bring = Some(*kind);
                }
            }
        });
        ui.add_space(20.0);
    }

    text(ui, "Hotkeys", 1.3, strong, 3.0);
    let what = "In the style of which editor should the hotkeys be?";
    text(ui, what, 1.0, soft, 9.0);
    // Notepad++, then the editors by how close their settings are to it
    let order = [
        Hotkeys::Keys(Preset::NotepadPlusPlus),
        Hotkeys::Keys(Preset::Zed),
        Hotkeys::Keys(Preset::VsCode),
        Hotkeys::Keys(Preset::Sublime),
        Hotkeys::Keys(Preset::JetBrains),
        Hotkeys::Keys(Preset::Emacs),
        Hotkeys::Vim,
    ];
    let columns = match ui.available_width() {
        // all of them in one row
        w if w > 1450.0 => order.len(),
        w if w > 800.0 => 4,
        w if w > 560.0 => 3,
        w if w > 450.0 => 2,
        _ => 1,
    };
    cards(ui, columns, order.len(), 92.0, |ui, r, k| {
        let p = order[k];
        let on = st.hotkeys == p;
        if card(ui, r, ("hotkeys", k), p.name(), on, k == 0) {
            st.hotkeys = p;
        }
        let examples: Vec<(&str, &str)> = match p {
            Hotkeys::Keys(p) => st.examples[p.index()]
                .iter()
                .take(3)
                .map(|(what, key)| (*what, key.as_str()))
                .collect(),
            Hotkeys::Vim => VIM_EXAMPLES.to_vec(),
        };
        for (k, (what, key)) in examples.into_iter().enumerate() {
            let y = r.top() + 38.0 + k as f32 * 16.0;
            let right = pos2(r.right() - 12.0, y);
            let clip = ui.painter().with_clip_rect(r);
            clip.text(
                pos2(r.left() + 12.0, y),
                Align2::LEFT_CENTER,
                crate::native_lang::ui(what),
                font(0.95),
                soft,
            );
            clip.text(right, Align2::RIGHT_CENTER, key, font(0.95), strong);
        }
    });
    if st.hotkeys == Hotkeys::Vim {
        ui.add_space(8.0);
        let note = "Vim mode: the editor starts in Normal mode, and i lets you type. \
                    The menus keep Notepad++'s keys.";
        text(ui, note, 1.0, soft, 0.0);
    }
    if st.hotkeys != now && st.hotkeys.preset() != preset && !st.first {
        ui.add_space(8.0);
        let note = "The keys of the other style replace those you gave to commands yourself.";
        text(ui, note, 1.0, ui.visuals().warn_fg_color, 0.0);
    }

    ui.add_space(20.0);
    text(ui, "Preferences", 1.3, strong, 3.0);
    let what = "Which editor's settings should Preferences look and be sorted like?";
    text(ui, what, 1.0, soft, 9.0);
    // these are three: beside each other, or below
    let columns = if columns < 3 { 1 } else { 3 };
    let order = [
        (Style::Npp, "Pages, with a tab for each topic"),
        (Style::Zed, "Pages and sections, controls at the side"),
        (Style::VsCode, "One long list to search, by setting ID"),
    ];
    cards(ui, columns, order.len(), 164.0, |ui, r, k| {
        let (style, what) = order[k];
        let on = st.look == style;
        if card(ui, r, ("look", k), style.name(), on, k == 0) {
            st.look = style;
        }
        let clip = ui.painter().with_clip_rect(r);
        clip.text(
            pos2(r.left() + 12.0, r.top() + 38.0),
            Align2::LEFT_CENTER,
            crate::native_lang::ui(what),
            font(0.95),
            soft,
        );
        let sketch = Rect::from_min_max(
            pos2(r.left() + 12.0, r.top() + 52.0),
            r.max - vec2(12.0, 12.0),
        );
        preview(ui, sketch, style);
    });

    ui.add_space(20.0);
    text(ui, "Graphics", 1.3, strong, 3.0);
    let what = "What should NotepadEX draw with? Automatic is right for most computers.";
    text(ui, what, 1.0, soft, 9.0);
    let room = Rect::from_min_size(
        ui.cursor().min + vec2(PAD, 0.0),
        vec2(ui.available_width() - 2.0 * PAD, 0.0),
    );
    let used = ui
        .scope_builder(UiBuilder::new().max_rect(room), |ui| {
            crate::gpu::panel(gpu, ui);
        })
        .response
        .rect;
    ui.advance_cursor_after_rect(used);

    ui.add_space(20.0);
    text(ui, "Frame Rate", 1.3, strong, 3.0);
    let what = "How often should the window be drawn?";
    text(ui, what, 1.0, soft, 9.0);
    rates(ui, columns, &mut st.rate);
    ui.add_space(16.0);
}

/// Some of the frame rates of Preferences, and the sliders. One that is only
/// there stays in use until another is chosen here.
fn rates(ui: &mut Ui, columns: usize, rate: &mut frame_rate::Chosen) {
    let soft = muted(ui);
    let order = [
        (
            frame_rate::VARIABLE,
            "Variable",
            "Only when something changes. Saves power.",
        ),
        (
            frame_rate::CONSTANT,
            "Constant 60",
            "60 times a second. Effects move evenly.",
        ),
        (
            frame_rate::CUSTOMIZABLE,
            "Customizable",
            "As often as you set below.",
        ),
    ];
    cards(ui, columns, order.len(), 70.0, |ui, r, k| {
        let (mode, name, what) = order[k];
        if card(ui, r, ("rate", k), name, rate.mode == mode, k == 0) {
            rate.mode = mode;
        }
        let p = ui.painter().with_clip_rect(r);
        let g = p.layout(
            crate::native_lang::ui(what).into_owned(),
            font(0.95),
            soft,
            r.width() - 24.0,
        );
        p.galley(r.min + vec2(12.0, 32.0), g, soft);
    });
    if !order.iter().any(|(mode, ..)| *mode == rate.mode) {
        ui.add_space(8.0);
        let now = frame_rate::MODES[rate.mode.min(frame_rate::MODES.len() - 1)];
        let note = format!("Now: {now}, as chosen in Preferences > Graphics.");
        text(ui, &note, 1.0, soft, 0.0);
    }
    ui.add_space(12.0);
    let room = Rect::from_min_size(
        ui.cursor().min + vec2(PAD, 0.0),
        vec2(ui.available_width() - 2.0 * PAD, 0.0),
    );
    let used = ui
        .scope_builder(UiBuilder::new().max_rect(room), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            rate.sliders(ui);
        })
        .response
        .rect;
    ui.advance_cursor_after_rect(used);
}

/// `n` cards of `height` in rows of `columns`.
fn cards(
    ui: &mut Ui,
    columns: usize,
    n: usize,
    height: f32,
    mut draw: impl FnMut(&mut Ui, Rect, usize),
) {
    let rows = n.div_ceil(columns);
    let width = ui.available_width() - 2.0 * PAD;
    let size = vec2(ui.available_width(), rows as f32 * (height + GAP) - GAP);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let w = (width - (columns - 1) as f32 * GAP) / columns as f32;
    for k in 0..n {
        let x = r.left() + PAD + (k % columns) as f32 * (w + GAP);
        let y = r.top() + (k / columns) as f32 * (height + GAP);
        draw(
            ui,
            Rect::from_min_size(pos2(x.round(), y), vec2(w.floor(), height)),
            k,
        );
    }
}

/// One of the things to choose from; true when it was clicked.
fn card(ui: &mut Ui, r: Rect, id: (&str, usize), name: &str, on: bool, usual: bool) -> bool {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    let full = match usual {
        true => format!("{name} (default)"),
        false => name.to_string(),
    };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &full));
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    let v = ui.visuals();
    let accent = dialog::accent(v);
    let mut fill = dialog::card_fill(v);
    if on {
        fill = fill.lerp_to_gamma(accent, 0.12);
    } else if resp.hovered() {
        fill = fill.lerp_to_gamma(accent, 0.05);
    }
    let edge = if on || resp.has_focus() {
        Stroke::new(2.0, accent)
    } else {
        Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color)
    };
    let p = ui.painter();
    p.rect(r, 8.0, fill, edge, egui::StrokeKind::Inside);
    let y = r.top() + 18.0;
    let dot = pos2(r.left() + 19.0, y);
    let ring = if on { accent } else { muted(ui) };
    p.circle_stroke(dot, 6.0, Stroke::new(1.3, ring));
    if on {
        p.circle_filled(dot, 3.4, accent);
    }
    p.text(
        pos2(dot.x + 13.0, y),
        Align2::LEFT_CENTER,
        crate::native_lang::ui(name),
        font(1.15),
        v.strong_text_color(),
    );
    if usual {
        let g = p.layout_no_wrap(
            crate::native_lang::ui("Default").into_owned(),
            font(0.9),
            accent,
        );
        let at = pos2(r.right() - 18.0 - g.size().x, y - g.size().y / 2.0);
        let badge = Rect::from_min_size(at, g.size()).expand2(vec2(6.0, 2.0));
        p.rect_filled(badge, 8.0, accent.gamma_multiply(0.18));
        p.galley(at, g, accent);
    }
    resp.clicked()
}

/// A small sketch of the Preferences window in a style.
fn preview(ui: &Ui, r: Rect, style: Style) {
    let v = ui.visuals();
    let accent = dialog::accent(v);
    let ink = |a: f32| v.window_fill.lerp_to_gamma(v.text_color(), a);
    let p = ui.painter().with_clip_rect(r);
    p.rect(
        r,
        4.0,
        v.window_fill,
        Stroke::new(1.0, ink(0.2)),
        egui::StrokeKind::Inside,
    );
    let bar = |x: f32, y: f32, w: f32, h: f32, c: Color32| {
        let at = Rect::from_min_size(r.min + vec2(x, y), vec2(w, h));
        p.rect_filled(at, h / 2.0, c);
    };
    let (w, h) = (r.width(), r.height());
    match style {
        Style::Npp => {
            for k in 0..8 {
                let on = k == 1;
                let c = if on { accent } else { ink(0.35) };
                bar(
                    8.0,
                    9.0 + k as f32 * 11.0,
                    34.0 + (k * 7 % 18) as f32,
                    4.0,
                    c,
                );
            }
            let x = 72.0;
            for (y, h) in [(8.0, 40.0), (54.0, h - 62.0)] {
                let at = Rect::from_min_size(r.min + vec2(x, y), vec2(w - x - 8.0, h));
                p.rect_stroke(
                    at,
                    3.0,
                    Stroke::new(1.0, ink(0.25)),
                    egui::StrokeKind::Inside,
                );
                for k in 0..((h - 8.0) / 11.0) as usize {
                    let y = y + 9.0 + k as f32 * 11.0;
                    bar(x + 8.0, y - 1.0, 6.0, 6.0, ink(0.5));
                    bar(x + 19.0, y, 40.0 + (k * 23 % 30) as f32, 4.0, ink(0.35));
                }
            }
        }
        Style::Zed => {
            let side = Rect::from_min_size(r.min, vec2(62.0, h)).shrink(1.0);
            p.rect_filled(side, 3.0, ink(0.06));
            bar(8.0, 8.0, 46.0, 7.0, ink(0.18));
            for k in 0..6 {
                let c = if k == 1 { accent } else { ink(0.35) };
                bar(
                    8.0,
                    24.0 + k as f32 * 12.0,
                    26.0 + (k * 9 % 16) as f32,
                    4.0,
                    c,
                );
            }
            for k in 0..4 {
                let y = 12.0 + k as f32 * 23.0;
                bar(74.0, y, 38.0 + (k * 13 % 20) as f32, 4.0, ink(0.6));
                bar(74.0, y + 8.0, 62.0, 3.0, ink(0.25));
                let on = k % 2 == 0;
                let c = if on { accent } else { ink(0.3) };
                bar(w - 26.0, y, 16.0, 9.0, c);
                p.hline(
                    (r.left() + 74.0)..=(r.right() - 10.0),
                    r.top() + y + 16.5,
                    Stroke::new(1.0, ink(0.12)),
                );
            }
        }
        Style::VsCode => {
            let field = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(w - 16.0, 10.0));
            p.rect_stroke(
                field,
                2.0,
                Stroke::new(1.0, ink(0.35)),
                egui::StrokeKind::Inside,
            );
            for k in 0..6 {
                bar(
                    8.0,
                    28.0 + k as f32 * 11.0,
                    28.0 + (k * 11 % 18) as f32,
                    4.0,
                    ink(0.35),
                );
            }
            for k in 0..3 {
                let y = 28.0 + k as f32 * 26.0;
                if k == 1 {
                    bar(63.0, y - 2.0, 2.0, 20.0, accent);
                }
                bar(70.0, y, 24.0, 4.0, ink(0.3));
                bar(97.0, y, 34.0, 4.0, ink(0.65));
                bar(70.0, y + 9.0, 8.0, 8.0, ink(0.3));
                bar(82.0, y + 11.0, w - 110.0, 3.0, ink(0.25));
            }
        }
    }
}

/// Done; true when it was clicked, or Enter pressed.
fn footer(ui: &mut Ui, r: Rect, st: &State) -> bool {
    let edge = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter().hline(r.x_range(), r.top(), edge);
    let button = Rect::from_center_size(
        pos2(r.right() - PAD - 55.0, r.center().y),
        vec2(110.0, 28.0),
    );
    let label = if st.first { "Get Started" } else { "Done" };
    let resp = ui.put(button, dialog::primary_button(ui.visuals(), label));
    // Enter on a card chooses it
    let free = ui.memory(|m| m.focused()).is_none();
    resp.clicked() || free && ui.input(|i| i.key_pressed(egui::Key::Enter))
}
