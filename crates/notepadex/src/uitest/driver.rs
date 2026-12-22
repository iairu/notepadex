//! NotepadEX with a pointer and a keyboard, and what it shows.

use super::raster::{self, Textures};
use crate::app::App;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportCommand};
use egui_kittest::kittest::NodeT;
use egui_kittest::Harness;
use std::path::{Path, PathBuf};

/// The size of the window, unless a test asks for another.
pub const SIZE: egui::Vec2 = egui::vec2(1280.0, 900.0);

/// Something on the screen, as a screen reader sees it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub role: Role,
    pub label: String,
    pub value: String,
    pub rect: Rect,
    pub enabled: bool,
    pub toggled: Option<bool>,
    pub selected: bool,
    /// The dialog it is in.
    pub dialog: Option<String>,
}

pub struct Ui {
    pub h: Harness<'static, App>,
    textures: Textures,
    size: egui::Vec2,
    /// The clipboard: what was copied, and what Paste pastes.
    pub clipboard: String,
    /// What the window was asked to do ("Close", "Fullscreen(true)").
    pub window: Vec<String>,
}

impl Ui {
    /// Starts NotepadEX with `files` open.
    pub fn start(dark: bool, files: &[PathBuf]) -> Ui {
        Ui::sized(dark, files, SIZE)
    }

    pub fn sized(dark: bool, files: &[PathBuf], size: egui::Vec2) -> Ui {
        std::env::set_var("NOTEPADEX_THEME", if dark { "black" } else { "light" });
        let textures = Textures::default();
        let mut args: Vec<std::ffi::OsString> = vec!["-multiInst".into(), "-nosession".into()];
        args.extend(files.iter().map(|f| f.into()));
        let launch = crate::platform::Launch::parse(args);
        let h = Harness::builder()
            .with_size(size)
            .with_max_steps(8)
            // both are looked for on every screen by `looks`
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .with_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            })
            .renderer(textures.clone())
            .build_eframe(|cc| App::new(cc, launch));
        let mut ui = Ui {
            h,
            textures,
            size,
            clipboard: String::new(),
            window: Vec::new(),
        };
        ui.settle();
        super::take_ran();
        super::take_outside();
        ui
    }

    pub fn app(&mut self) -> &mut App {
        self.h.state_mut()
    }

    pub fn text(&mut self) -> String {
        self.app().doc().text()
    }

    /// One frame. The system's part of it: the clipboard and the window.
    pub fn frame(&mut self) {
        self.h.step();
        let mut events = Vec::new();
        for c in &self.h.output().platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                self.clipboard = t.clone();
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
            self.h.step();
        }
    }

    /// Frames until the program has nothing left to do at once.
    pub fn settle(&mut self) {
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

    pub fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.settle();
    }

    pub fn type_text(&mut self, text: &str) {
        self.h.event(Event::Text(text.to_string()));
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

    /// The control called `label`, in `dialog` when one is given.
    pub fn find(&self, dialog: Option<&str>, label: &str) -> Option<Seen> {
        self.seen().into_iter().find(|s| {
            s.label == label
                && s.role != Role::Label
                && dialog.is_none_or(|d| s.dialog.as_deref() == Some(d))
        })
    }

    /// Clicks the control called `label`.
    #[track_caller]
    pub fn click(&mut self, dialog: Option<&str>, label: &str) {
        let Some(s) = self.find(dialog, label) else {
            let all: Vec<_> = self
                .seen()
                .into_iter()
                .filter(|s| dialog.is_none() || s.dialog.as_deref() == dialog)
                .map(|s| format!("{:?} {:?}", s.role, s.label))
                .collect();
            panic!("no {label:?} in {dialog:?}: {}", all.join(", "));
        };
        self.click_at(s.rect.center());
    }

    /// What the status bar says after a command.
    pub fn message(&mut self) -> Option<String> {
        self.app().status_message.take().map(|m| m.0)
    }

    pub fn picture(&self) -> raster::Image {
        self.draw(self.h.output().shapes.clone())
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

pub fn save(image: &raster::Image, path: &Path) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    image::save_buffer(
        path,
        image.px.as_flattened(),
        image.size[0] as u32,
        image.size[1] as u32,
        image::ColorType::Rgba8,
    )
    .unwrap();
}
