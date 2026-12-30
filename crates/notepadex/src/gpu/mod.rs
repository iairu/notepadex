//! Preferences > Graphics, NotepadEX's own page, and the same choice in the
//! setup: what the window is drawn with, on which graphics card, and what
//! draws the letters. Beside the one in use is what a frame takes now.
//!
//! Nobody can choose what does not work: every way to draw is tested in a
//! process of its own first ([`probe`]), and a start with one goes back to
//! Automatic by itself when it fails or is not kept ([`choice`]).

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod cards;
#[cfg(not(target_arch = "wasm32"))]
pub mod choice;
mod meter;
#[cfg(not(target_arch = "wasm32"))]
pub mod probe;

pub use meter::{frames_in_a_second, measured};

use crate::app::App;
use crate::dialog;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, UiBuilder};

pub const PAGE: &str = "Graphics";
/// Where the page has room for [`panel`].
const AREA: &str = "IDC_GRAPHICS_AREA_STATIC";
const TRY: &str = "IDC_GRAPHICS_TRY_BUTTON";
const TEST: &str = "IDC_GRAPHICS_TEST_BUTTON";

/// Which of the rendering modes ([`crate::rendering`]) draw letters in
/// another way.
const LETTERS: [(u8, &str); 3] = [
    (1, "DirectWrite"),
    (0, "GDI"),
    (3, "DirectWrite, with the contrast of GDI"),
];

#[cfg(not(target_arch = "wasm32"))]
type Told = (String, Option<choice::Test>);

#[derive(Default)]
pub struct State {
    /// The panel was drawn since the last frame, and before that one.
    shown: bool,
    was_shown: bool,
    /// Selected, and not in use yet.
    selected: Option<Option<String>>,
    /// The rendering mode, and another that was chosen in the panel.
    letters: u8,
    new_letters: Option<u8>,
    apply: bool,
    test_again: bool,
    /// What the panel lists besides Automatic.
    offers: Vec<cards::Offer>,
    /// What a start with a choice that failed has to say.
    note: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    desktop: desktop::Desktop,
}

/// How a way can be chosen now.
enum Status {
    Good(f32),
    Testing,
    Waiting,
    Bad(String),
}

// ----- the panel ---------------------------------------------------------------

fn font(scale: f32) -> FontId {
    let f = dialog::font();
    FontId::new((f.size * scale * 2.0).round() / 2.0, f.family)
}

fn muted(ui: &Ui) -> Color32 {
    let v = ui.visuals();
    v.text_color().lerp_to_gamma(v.window_fill, 0.3)
}

/// The ways to draw, one below the other, as wide as `ui`.
pub fn panel(st: &mut State, ui: &mut Ui) {
    st.shown = true;
    ui.spacing_mut().item_spacing.y = 2.0;
    let now = st.in_use();
    let chosen = st.selected.clone().unwrap_or_else(|| now.clone());
    let automatic = match (crate::platform::IS_WEB, st.offers.is_empty()) {
        (true, _) => "the browser draws with WebGL".to_owned(),
        (_, true) => "OpenGL, on the graphics card the system chooses".to_owned(),
        _ => match st.current_way() {
            Some(way) if now.is_none() => crate::said!("recommended: now {way}"),
            _ => "recommended".to_owned(),
        },
    };
    let mut pick = None;
    let live = meter::text(ui.ctx());
    if row(
        ui,
        0,
        "Automatic",
        &automatic,
        chosen.is_none(),
        st.automatic_status().as_ref(),
        now.is_none().then_some(&live),
    ) {
        pick = Some(None);
    }
    for (n, offer) in st.offers.iter().enumerate() {
        let id = Some(offer.id.clone());
        let status = st.status(&offer.id);
        let live = (now == id).then_some(&live);
        if row(
            ui,
            n + 1,
            &offer.name,
            &offer.what,
            chosen == id,
            Some(&status),
            live,
        ) {
            pick = Some(id);
        }
    }
    if let Some(pick) = pick {
        st.selected = (pick != now).then_some(pick);
    }
    if cfg!(windows) {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            // each button nearer to its own name than to the next one
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.label("Letters are drawn by");
            for (mode, name) in LETTERS {
                // (the other modes draw letters as DirectWrite does)
                let on = match st.letters {
                    0 | 3 => st.letters == mode,
                    _ => mode == 1,
                };
                if ui.radio(on, name).clicked() && !on {
                    st.new_letters = Some(mode);
                }
            }
        });
    }
    ui.add_space(6.0);
    let changes = st.selected.is_some();
    let hint = if st.offers.is_empty() {
        ""
    } else if changes {
        "NotepadEX starts again to use it, and asks whether to keep it. Without an answer it goes back by itself."
    } else {
        "Only what draws correctly on this computer can be chosen. Compare the ms of the tests: each drew the same picture. \"Now\" is all the work of a frame, without the wait for the screen."
    };
    ui.label(egui::RichText::new(hint).font(font(0.95)).color(muted(ui)));
    // (in the setup it may be scrolled out of sight)
    if ui.is_rect_visible(ui.min_rect()) {
        meter::keep_drawing(ui.ctx());
    }
}

/// One of the ways; true when it was clicked. `live`: it is in use.
fn row(
    ui: &mut Ui,
    n: usize,
    name: &str,
    what: &str,
    on: bool,
    status: Option<&Status>,
    live: Option<&String>,
) -> bool {
    let good = live.is_some() || status.is_none_or(|s| matches!(s, Status::Good(_)));
    // the same picture for each, so that they can be compared
    let tested = match status {
        None => String::new(),
        Some(Status::Good(ms)) => crate::said!("{} when tested", meter::ms(*ms)),
        Some(Status::Testing) => crate::native_lang::ui("testing...").into_owned(),
        Some(Status::Waiting) => crate::native_lang::ui("not tested yet").into_owned(),
        // (it draws this window)
        Some(Status::Bad(_)) if live.is_some() => String::new(),
        Some(Status::Bad(_)) => crate::native_lang::ui("does not work here").into_owned(),
    };
    let live = live.map(|l| crate::said!("now {l}"));
    let (name, what) = (
        crate::native_lang::name(name),
        crate::native_lang::name(what),
    );
    let (name, what) = (name.as_ref(), what.as_ref());
    let size = vec2(ui.available_width(), 24.0);
    let sense = if good { Sense::click() } else { Sense::hover() };
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui.interact(r, ui.scope_id().with(("way", n)), sense);
    let full = [live.as_deref(), Some(tested.as_str())]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let full = format!("{name}, {what}. {full}");
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, good, on, full.as_str())
    });
    let v = ui.visuals();
    let accent = dialog::accent(v);
    let faint = |c: Color32| {
        if good {
            c
        } else {
            c.lerp_to_gamma(v.window_fill, 0.45)
        }
    };
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    if resp.has_focus() || (good && resp.hovered()) {
        p.rect_filled(r, dialog::RADIUS, accent.gamma_multiply(0.12));
    }
    let dot = pos2(r.left() + 11.0, r.center().y);
    let ring = if on { accent } else { muted(ui) };
    p.circle_stroke(dot, 6.0, Stroke::new(1.3, faint(ring)));
    if on {
        p.circle_filled(dot, 3.4, accent);
    }
    let strong = faint(v.strong_text_color());
    let soft = faint(muted(ui));
    let at = pos2(dot.x + 14.0, r.center().y);
    let end = r.right_center() - vec2(6.0, 0.0);
    let mut end = p.text(end, Align2::RIGHT_CENTER, &tested, font(1.0), soft);
    if let Some(live) = live {
        let gap = if tested.is_empty() { 0.0 } else { 14.0 };
        let at = end.left_center() - vec2(gap, 0.0);
        end = p.text(at, Align2::RIGHT_CENTER, live, font(1.0), accent);
    }
    let name = p.text(at, Align2::LEFT_CENTER, name, font(1.05), strong);
    let room = Rect::from_min_max(r.min, pos2(end.left() - 10.0, r.bottom()));
    let whole = p.with_clip_rect(room.intersect(p.clip_rect())).text(
        pos2(name.right() + 10.0, at.y),
        Align2::LEFT_CENTER,
        what,
        font(1.0),
        soft,
    );
    let clicked = resp.clicked();
    if let (Some(Status::Bad(why)), false) = (status, good) {
        resp.on_hover_text(format!("{what}: {why}."));
    } else if whole.right() > room.right() {
        resp.on_hover_text(what);
    }
    clicked
}

/// How wide a control of the page is on one that is `page` wide.
pub fn width(c: &nex_rc::Control, page: Option<i32>) -> i32 {
    // (as far from the right edge as the controls at the left are from theirs)
    page.map_or(c.w, |page| c.w.min(page - c.x - c.x.min(8)))
}

/// The page of Preferences: the panel, where its template has room.
/// `width`: that of the page in dialog units, when it is a phone's.
pub fn page(st: &mut State, ui: &mut Ui, origin: egui::Pos2, page: usize, width: Option<i32>) {
    let (title, name) = crate::dialogs::PREFERENCE_PAGES[page];
    if title != PAGE {
        return;
    }
    let dialog = crate::dialogs::preference_template(name);
    let Some(area) = dialog.control(AREA) else {
        return;
    };
    let mut rect = dialog::rect_px(origin, area);
    rect.set_width(self::width(area, width) as f32 * dialog::DLU_X);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("graphics"));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(&mut ui, |ui| panel(st, ui));
}

/// The buttons of the page.
pub fn page_events(app: &mut App, events: &dialog::DialogEvents) {
    match events.clicked.as_deref() {
        Some(TRY) => app.gpu.done(),
        Some(TEST) => app.gpu.test_again = true,
        _ => {}
    }
}

/// Which of them can be used.
fn sync_buttons(app: &mut App) {
    let (changes, idle) = (app.gpu.selected.is_some(), app.gpu.idle());
    let some = !app.gpu.offers.is_empty();
    let page = app.dialogs.preference_page_mut(PAGE);
    crate::prefs::grey(page, TRY, !changes);
    crate::prefs::grey(page, TEST, !(some && idle));
}

impl State {
    /// The setup was finished: what was selected there is used.
    pub fn done(&mut self) {
        self.apply = self.selected.is_some();
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::{State, Status};

    impl State {
        pub(super) fn in_use(&self) -> Option<String> {
            None
        }

        pub(super) fn status(&self, _: &str) -> Status {
            Status::Waiting
        }

        pub(super) fn idle(&self) -> bool {
            false
        }

        pub(super) fn current_way(&self) -> Option<String> {
            None
        }

        pub(super) fn automatic_status(&self) -> Option<Status> {
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub fn frame(app: &mut App, _: &egui::Context) {
    app.gpu.shown = false;
    sync_buttons(app);
}

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{frame, logic};

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::*;
    use choice::Stored;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::mpsc::{channel, Receiver, TryRecvError};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// Without an answer after this, a choice is not kept.
    const KEEP_SECS: u64 = 15;

    /// Tests that run on a thread of their own, one after the other.
    struct Tests {
        told: Receiver<Told>,
        stop: Arc<AtomicBool>,
        now: String,
    }

    impl Drop for Tests {
        fn drop(&mut self) {
            self.stop.store(true, Relaxed);
        }
    }

    #[derive(Default)]
    pub struct Desktop {
        /// The cards were looked for.
        known: bool,
        cards: Vec<cards::Card>,
        stored: Stored,
        tests: Option<Tests>,
        /// The window on trial was there from then on.
        since: Option<Instant>,
        /// The rendering mode asked for DirectX, and that was looked into.
        directx: bool,
        started: bool,
        settled: bool,
    }

    impl State {
        pub(super) fn in_use(&self) -> Option<String> {
            choice::id()
        }

        pub(super) fn idle(&self) -> bool {
            self.desktop.tests.is_none()
        }

        pub(super) fn current_way(&self) -> Option<String> {
            crate::graphics::known()
        }

        /// The test of what Automatic draws with, when it is known.
        pub(super) fn automatic_status(&self) -> Option<Status> {
            if choice::id().is_some() {
                return None;
            }
            let ms = self.desktop.stored.tested(crate::graphics::in_use()?)?;
            Some(Status::Good(ms))
        }

        pub(super) fn status(&self, id: &str) -> Status {
            let d = &self.desktop;
            if d.tests.as_ref().is_some_and(|t| t.now == id) {
                return Status::Testing;
            }
            match d.stored.tests.get(id) {
                None => Status::Waiting,
                Some(t) if t.ok => Status::Good(t.ms),
                Some(t) => Status::Bad(t.why.clone()),
            }
        }

        /// The panel came into sight: what there is to choose, and the tests
        /// that are still to be made.
        fn look(&mut self, ctx: &egui::Context) {
            let d = &mut self.desktop;
            if !d.known {
                d.known = true;
                d.cards = cards::list();
                self.offers = cards::offers(&d.cards);
            }
            d.stored = choice::stored(&d.cards);
            self.test(ctx);
        }

        fn test(&mut self, ctx: &egui::Context) {
            let d = &mut self.desktop;
            let left: Vec<String> = self
                .offers
                .iter()
                .map(|o| o.id.clone())
                .filter(|id| !d.stored.tests.contains_key(id))
                .collect();
            // the interface tests have no window, and start no programs
            if left.is_empty() || d.tests.is_some() || cfg!(test) {
                return;
            }
            let (tell, told) = channel();
            let stop = Arc::new(AtomicBool::new(false));
            let (stopped, cards, ctx) = (stop.clone(), d.cards.clone(), ctx.clone());
            let run = move || {
                for id in left {
                    if stopped.load(Relaxed) || tell.send((id.clone(), None)).is_err() {
                        return;
                    }
                    let test = probe::test(&id, &cards, choice::PATIENCE);
                    let _ = tell.send((id, Some(test)));
                    ctx.request_repaint();
                }
            };
            let thread = std::thread::Builder::new().name("graphics tests".into());
            if thread.spawn(run).is_ok() {
                let now = String::new();
                d.tests = Some(Tests { told, stop, now });
            }
        }

        fn receive(&mut self) {
            let d = &mut self.desktop;
            let Some(tests) = &mut d.tests else {
                return;
            };
            loop {
                match tests.told.try_recv() {
                    Ok((id, None)) => tests.now = id,
                    Ok((id, Some(test))) => {
                        choice::store_test(&d.cards, &id, test.clone());
                        d.stored.tests.insert(id, test);
                    }
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => break,
                }
            }
            d.tests = None;
        }
    }

    fn rendering_mode(app: &App) -> u8 {
        let page = app.dialogs.preference_page("MISC.");
        crate::prefs::choice(page, crate::rendering::SETTING) as u8
    }

    fn set_rendering_mode(app: &mut App, mode: u8) {
        let page = app.dialogs.preference_page_mut("MISC.");
        page.selected
            .insert(crate::rendering::SETTING.into(), mode.into());
    }

    /// NotepadEX starts again without the choice.
    fn go_back(app: &mut App, answered: bool) {
        choice::give_back(answered);
        if rendering_mode(app) == crate::rendering::DIRECTX {
            set_rendering_mode(app, crate::rendering::DEFAULT);
        }
        crate::safe_start::restart(app);
    }

    /// Before every frame, also while the window is hidden.
    pub fn logic(app: &mut App, ctx: &egui::Context) {
        choice::alive();
        if !choice::on_trial() {
            let d = &mut app.gpu.desktop;
            if !d.settled && crate::safe_start::started_well() {
                d.settled = true;
                choice::over();
            }
            return;
        }
        // whoever types the password sees that it draws
        if app.is_locked() || app.is_exiting() {
            app.gpu.desktop.since = None;
            return;
        }
        let since = *app.gpu.desktop.since.get_or_insert_with(Instant::now);
        if since.elapsed().as_secs() >= KEEP_SECS {
            go_back(app, false);
        } else {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    pub fn frame(app: &mut App, ctx: &egui::Context) {
        let st = &mut app.gpu;
        if !std::mem::replace(&mut st.desktop.started, true) {
            st.note = choice::take_note();
            #[cfg(windows)]
            if st.note.is_none() {
                st.note = crate::sharpness::take_note();
            }
        }
        let shown = std::mem::take(&mut st.shown);
        if shown && !st.was_shown {
            st.look(ctx);
        } else if !shown && st.was_shown {
            // the test that runs ends by itself
            st.desktop.tests = None;
            st.selected = st.selected.take().filter(|_| st.apply);
        }
        st.was_shown = shown;
        st.receive();
        if std::mem::take(&mut st.test_again) {
            choice::forget_tests(&st.desktop.cards);
            st.desktop.stored = choice::stored(&st.desktop.cards);
            st.test(ctx);
        }
        if let Some(mode) = st.new_letters.take() {
            set_rendering_mode(app, mode);
        }
        if app.gpu.was_shown {
            sync_buttons(app);
        }
        directx_mode(app);
        app.gpu.letters = rendering_mode(app);
        if std::mem::take(&mut app.gpu.apply) {
            apply(app);
        }
        if choice::on_trial() {
            keep_window(app, ctx);
        } else if app.gpu.note.is_some() {
            note_window(app, ctx);
        }
    }

    fn apply(app: &mut App) {
        let Some(wanted) = app.gpu.selected.take() else {
            return;
        };
        choice::choose(&app.gpu.desktop.cards, wanted.as_deref());
        // that one asks for DirectX, where nothing else was chosen
        if rendering_mode(app) == crate::rendering::DIRECTX {
            set_rendering_mode(app, crate::rendering::DEFAULT);
        }
        choice::keep_nothing_of_this_start();
        crate::safe_start::restart(app);
    }

    /// MISC. > rendering mode > DirectX cannot be chosen where it failed.
    fn directx_mode(app: &mut App) {
        let wanted = rendering_mode(app) == crate::rendering::DIRECTX && cfg!(windows);
        let before = std::mem::replace(&mut app.gpu.desktop.directx, wanted);
        if !wanted || before || choice::id().is_some() {
            return;
        }
        let stored = choice::stored(&cards::list());
        if let Some(test) = stored.tests.get("directx").filter(|t| !t.ok) {
            app.gpu.note.get_or_insert_with(|| {
                format!(
                    "DirectX cannot draw NotepadEX on this computer: {}.",
                    test.why
                )
            });
            set_rendering_mode(app, crate::rendering::DEFAULT);
        }
    }

    fn keep_window(app: &mut App, ctx: &egui::Context) {
        let Some(since) = app.gpu.desktop.since else {
            return;
        };
        let left = KEEP_SECS.saturating_sub(since.elapsed().as_secs());
        let mut open = true;
        let mut answer = None;
        crate::os_window::simple(ctx, "keep-graphics", "Graphics", 440.0, &mut open, |ui| {
            ui.strong(format!(
                "NotepadEX now draws with {}.",
                crate::graphics::used()
            ));
            ui.label("Does everything look right? Look at the text, the menus and the toolbar.");
            ui.add_space(4.0);
            ui.label(format!(
                "Without an answer it goes back to what it was in {left} seconds."
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Keep It").clicked() {
                    answer = Some(true);
                }
                if ui.button("Go Back").clicked() {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(true) => choice::keep(),
            Some(false) => go_back(app, true),
            None if !open => go_back(app, true),
            None => {}
        }
    }

    fn note_window(app: &mut App, ctx: &egui::Context) {
        // once the main window is on the screen, or that would cover it
        if ctx.cumulative_pass_nr() < 10 {
            ctx.request_repaint();
            return;
        }
        let Some(note) = app.gpu.note.clone() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        crate::os_window::simple(ctx, "graphics-note", "Graphics", 440.0, &mut open, |ui| {
            ui.label(note);
            ui.add_space(10.0);
            close = ui.button("OK").clicked();
        });
        if close || !open {
            app.gpu.note = None;
        }
    }

    #[cfg(test)]
    impl State {
        /// As if the computer had these, and they were tested.
        pub fn pretend(&mut self, cards: Vec<cards::Card>, tests: Vec<(&str, choice::Test)>) {
            let d = &mut self.desktop;
            d.known = true;
            self.was_shown = false;
            self.offers = cards::offers(&cards);
            d.cards = cards;
            choice::pretend(&d.cards, tests);
        }
    }
}
