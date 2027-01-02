//! NotepadEX with a pointer and a keyboard, and what it shows.

use crate::app::App;
use crate::raster::{self, Textures};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportCommand};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use std::path::PathBuf;

/// Something on the screen, as a screen reader sees it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub role: Role,
    pub label: String,
    pub value: String,
    pub rect: Rect,
    pub enabled: bool,
    pub selected: bool,
    pub toggled: Option<bool>,
    /// The dialog it is in.
    pub dialog: Option<String>,
}

pub struct Ui {
    /// On the heap: it is 70 KB, copied several times where an unoptimized
    /// build moves it, and a test's thread has only 2 MB of stack.
    pub h: Box<Harness<'static, App>>,
    textures: Textures,
    pub size: egui::Vec2,
    /// The clipboard: what was copied, and what Paste pastes.
    pub clipboard: String,
    /// The picture that was copied last.
    pub copied_picture: Option<egui::ColorImage>,
    /// What the window was asked to do ("Close", "Fullscreen(true)").
    pub window: Vec<String>,
    /// The test has a slow disk (`saving::SLOW_DISK`) and looks at what
    /// happens while files are being saved.
    pub slow_disk: bool,
    /// Looks at the program after every frame (`robot`).
    pub on_frame: Option<fn(&mut App)>,
}

impl Ui {
    pub fn sized(dark: bool, files: &[PathBuf], size: egui::Vec2) -> Ui {
        Ui::paced(dark, files, size, 0.25)
    }

    /// With frames `step` seconds apart, for what happens between them.
    pub fn paced(dark: bool, files: &[PathBuf], size: egui::Vec2, step: f32) -> Ui {
        let mut args: Vec<std::ffi::OsString> = vec!["-multiInst".into(), "-nosession".into()];
        args.extend(files.iter().map(|f| f.into()));
        Ui::launched(dark, args, size, step)
    }

    /// As the command line `args` starts it.
    pub fn launched(dark: bool, args: Vec<std::ffi::OsString>, size: egui::Vec2, step: f32) -> Ui {
        std::env::set_var("NOTEPADEX_THEME", if dark { "black" } else { "light" });
        let textures = Textures::default();
        let launch = crate::platform::Launch::parse(args);
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        super::waits::begin();
        let h = Harness::builder()
            .with_size(size)
            .with_max_steps(8)
            .with_step_dt(step)
            // no system fonts here: documents and symbols may show boxes
            .allow_missing_glyphs()
            // `dialogs` does its own
            .with_accessibility_check(false)
            .with_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            })
            .renderer(textures.clone())
            .build_eframe(|cc| App::new(&cc.egui_ctx, launch));
        let mut ui = Ui {
            h: Box::new(h),
            textures,
            size,
            clipboard: String::new(),
            copied_picture: None,
            window: Vec::new(),
            slow_disk: false,
            on_frame: None,
        };
        // (the message is not in the way of tests that turn the effects on)
        ui.app().frame_rate.told = true;
        ui.settle();
        super::take_ran();
        super::take_outside();
        ui
    }

    /// The window gets another size, as when a phone is turned.
    pub fn resize(&mut self, size: egui::Vec2) {
        self.size = size;
        self.h.set_size(size);
        self.settle();
    }

    /// The scale of the screen. Not `set_pixels_per_point`, which sets the
    /// zoom: that is Interface Zoom's, and it puts its own back each frame.
    pub fn set_scale(&mut self, scale: f32) {
        let screen = self.h.input_mut().viewports.entry(egui::ViewportId::ROOT);
        screen.or_default().native_pixels_per_point = Some(scale);
    }

    pub fn app(&mut self) -> &mut App {
        self.h.state_mut()
    }

    pub fn text(&mut self) -> String {
        self.app().doc().text()
    }

    /// One frame. The system's part of it: the clipboard and the window.
    pub fn frame(&mut self) {
        self.step();
        let mut events = Vec::new();
        for c in &self.h.output().platform_output.commands {
            match c {
                egui::OutputCommand::CopyText(t) => self.clipboard = t.clone(),
                egui::OutputCommand::CopyImage(i) => self.copied_picture = Some(i.clone()),
                _ => {}
            }
        }
        for v in self.h.output().viewport_output.values() {
            for c in &v.commands {
                match c {
                    ViewportCommand::RequestPaste => {
                        events.push(Event::Paste(self.clipboard.clone()))
                    }
                    ViewportCommand::RequestCopy => events.push(Event::Copy),
                    ViewportCommand::RequestCut => events.push(Event::Cut),
                    ViewportCommand::Title(_) => {}
                    c => self.window.push(format!("{c:?}")),
                }
            }
        }
        if !events.is_empty() {
            for e in events {
                self.h.event(e);
            }
            self.step();
        }
    }

    fn step(&mut self) {
        // (what other threads look up on the disk, however slow it is now)
        crate::drives::all_answered();
        crate::later::finish(std::time::Duration::from_secs(1));
        self.h.step();
        if let Some(look) = self.on_frame {
            look(self.app());
        }
    }

    /// Frames until the program has nothing left to do at once, and what was
    /// saved is in its file, however busy the computer is.
    pub fn settle(&mut self) {
        self.quiet();
        if !self.slow_disk && self.app().saves.any() {
            crate::saving::wait_all(self.app());
            self.quiet();
        }
    }

    fn quiet(&mut self) {
        for _ in 0..3 {
            self.frame();
        }
        for _ in 0..12 {
            let again = self
                .h
                .output()
                .viewport_output
                .values()
                .any(|v| v.repaint_delay.is_zero());
            if !again {
                break;
            }
            self.frame();
        }
    }

    pub fn click_at(&mut self, pos: Pos2) {
        self.press_at(pos, PointerButton::Primary);
    }

    pub fn press_at(&mut self, pos: Pos2, button: PointerButton) {
        // a hand arrives before it presses
        self.hover(pos);
        for pressed in [true, false] {
            self.h.event(Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        self.settle();
    }

    pub fn hover(&mut self, pos: Pos2) {
        self.h.event(Event::PointerMoved(pos));
        self.settle();
    }

    /// Turns the wheel: up by `y` points.
    pub fn wheel(&mut self, y: f32) {
        self.wheel_with(Modifiers::NONE, y);
    }

    /// The same with keys held down.
    pub fn wheel_with(&mut self, modifiers: Modifiers, y: f32) {
        self.h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers,
        });
        // it glides to a stop
        for _ in 0..30 {
            self.frame();
        }
    }

    pub fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.settle();
    }

    pub fn type_text(&mut self, text: &str) {
        self.h.event(Event::Text(text.to_string()));
        self.settle();
    }

    /// What has the keyboard, for a test in which typing went nowhere.
    pub fn keyboard(&mut self) -> String {
        let ctx = self.h.ctx.clone();
        let id = ctx.memory(|m| m.focused());
        let at = id.and_then(|id| ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect)));
        let in_front = ctx.input(|i| i.focused);
        let dialogs: std::collections::BTreeSet<_> =
            self.seen().into_iter().filter_map(|s| s.dialog).collect();
        let app = self.app();
        let menus = crate::menu_bar::has_keys(app);
        let (palette, panel) = (
            app.palette.open,
            app.panels.dock.focus.key().map(str::to_string),
        );
        let modal = crate::os_window::modal_open();
        let view = &app.tab().view;
        format!(
            "{id:?} at {at:?}, in front {in_front}, menus {menus}, palette {palette}, \
             panel {panel:?}, modal {modal}, dialogs {dialogs:?}, wanted {}, read only {}",
            view.focus, view.read_only
        )
    }

    /// Scrolls to a control, as a screen reader does.
    pub fn reveal(&mut self, s: &Seen) {
        let by = egui_kittest::kittest::By::new().role(s.role);
        for n in self.h.query_all(by) {
            if n.rect() == s.rect && n.accesskit_node().label().unwrap_or_default() == s.label {
                n.scroll_to_me();
            }
        }
        self.settle();
    }

    /// Everything on the screen that has a place.
    pub fn seen(&self) -> Vec<Seen> {
        let mut out = Vec::new();
        fn walk(n: egui_kittest::Node<'_>, dialog: Option<&str>, out: &mut Vec<Seen>) {
            let a = n.accesskit_node();
            let mut own = None;
            if matches!(a.role(), Role::Dialog | Role::AlertDialog | Role::Window) {
                own = a.label().filter(|_| !a.is_root());
            }
            let dialog = own.as_deref().or(dialog);
            if a.bounding_box().is_some() && !a.is_hidden() {
                out.push(Seen {
                    role: a.role(),
                    label: a.label().unwrap_or_default(),
                    value: a.value().unwrap_or_default(),
                    rect: n.rect(),
                    enabled: !a.is_disabled(),
                    toggled: a.toggled().map(|t| t != egui::accesskit::Toggled::False),
                    selected: a.is_selected() == Some(true),
                    dialog: dialog.map(str::to_string),
                });
            }
            for c in n.children() {
                walk(c, dialog, out);
            }
        }
        walk(self.h.root(), None, &mut out);
        out
    }

    pub fn dialogs(&self) -> Vec<String> {
        let mut all: Vec<String> = self.seen().into_iter().filter_map(|s| s.dialog).collect();
        all.sort();
        all.dedup();
        all
    }

    /// What the status bar says after a command.
    pub fn message(&mut self) -> Option<String> {
        self.app().status_message.take().map(|m| m.0)
    }

    pub fn picture(&self) -> raster::Image {
        self.draw(self.h.output().shapes.clone())
    }

    /// A picture to look at, into the folder `NOTEPADEX_SHOTS` if it is set.
    pub fn shot(&self, name: &str) {
        let Some(dir) = std::env::var_os("NOTEPADEX_SHOTS") else {
            return;
        };
        let p = self.picture();
        let [w, h] = p.size.map(|n| n as u32);
        let path = PathBuf::from(dir).join(format!("{name}.png"));
        image::save_buffer(path, &p.px.concat(), w, h, image::ColorType::Rgba8).unwrap();
    }

    pub fn draw(&self, shapes: Vec<egui::epaint::ClippedShape>) -> raster::Image {
        let ppp = self.h.output().pixels_per_point;
        let meshes = self.h.ctx.tessellate(shapes, ppp);
        let size = [
            (self.size.x * ppp).round() as usize,
            (self.size.y * ppp).round() as usize,
        ];
        raster::draw(&meshes, &self.textures, size, ppp, [0, 0, 0, 255])
    }
}
