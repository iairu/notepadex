//! The icons of the Cloud Sync windows, drawn with lines in the colour of
//! the text around them, so that they fit every theme and need no files.

use egui::{vec2, Align, Atom, Button, Color32, Layout, Painter, Rect, Stroke, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Icon {
    Cloud,
    Check,
    Warning,
    Sync,
    Link,
    Unlink,
    Document,
    Windows,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Folder,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    AddFolder,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Download,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    History,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Pause,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Trash,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Restore,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Compare,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Computer,
    Open,
    Copy,
    Sliders,
    Keyboard,
    Palette,
    Code,
    Person,
    Lock,
}

/// Draws an icon in the square `r`. The shapes are on a grid of 16.
pub(super) fn paint(p: &Painter, r: Rect, icon: Icon, colour: Color32) {
    let s = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let pen = Stroke::new((1.25 * s).max(1.0), colour);
    let line = |points: &[(f32, f32)]| {
        p.line(points.iter().map(|&(x, y)| at(x, y)).collect(), pen);
    };
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32, round: f32| {
        let r = Rect::from_min_max(at(x0, y0), at(x1, y1));
        p.rect_stroke(r, round * s, pen, egui::StrokeKind::Middle);
    };
    let circle = |x: f32, y: f32, radius: f32| {
        p.circle_stroke(at(x, y), radius * s, pen);
    };
    let dot = |x: f32, y: f32, radius: f32| {
        p.circle_filled(at(x, y), radius * s, colour);
    };
    // clockwise from `from` to `to`, in degrees, 0 on the right
    let arc = |x: f32, y: f32, radius: f32, from: f32, to: f32| {
        let steps = 16;
        let points = (0..=steps).map(|i| {
            let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
            at(x + radius * a.cos(), y + radius * a.sin())
        });
        p.line(points.collect(), pen);
    };
    let folder = || {
        line(&[
            (1.5, 13.0),
            (1.5, 3.5),
            (6.0, 3.5),
            (7.5, 5.5),
            (14.5, 5.5),
            (14.5, 13.0),
            (1.5, 13.0),
            (1.5, 12.0),
        ]);
    };
    match icon {
        Icon::Cloud => {
            arc(4.6, 9.8, 3.2, 90.0, 250.0);
            arc(8.0, 6.8, 3.9, 180.0, 345.0);
            arc(11.8, 9.8, 3.2, 270.0, 450.0);
            line(&[(4.6, 13.0), (11.8, 13.0)]);
        }
        Icon::Check => {
            circle(8.0, 8.0, 6.3);
            line(&[(5.0, 8.3), (7.2, 10.5), (11.2, 5.9)]);
        }
        Icon::Warning => {
            line(&[
                (8.0, 2.0),
                (14.5, 13.5),
                (1.5, 13.5),
                (8.0, 2.0),
                (8.6, 3.0),
            ]);
            line(&[(8.0, 6.2), (8.0, 9.8)]);
            dot(8.0, 11.6, 0.8);
        }
        Icon::Sync => {
            arc(8.0, 8.0, 5.6, 190.0, 335.0);
            arc(8.0, 8.0, 5.6, 10.0, 155.0);
            line(&[(13.6, 2.4), (13.4, 5.8), (10.0, 5.6)]);
            line(&[(2.4, 13.6), (2.6, 10.2), (6.0, 10.4)]);
        }
        Icon::Link | Icon::Unlink => {
            line(&[(6.5, 5.0), (4.0, 5.0)]);
            arc(4.2, 8.0, 3.0, 90.0, 270.0);
            line(&[(4.0, 11.0), (6.5, 11.0)]);
            line(&[(9.5, 5.0), (12.0, 5.0)]);
            arc(11.8, 8.0, 3.0, -90.0, 90.0);
            line(&[(12.0, 11.0), (9.5, 11.0)]);
            if icon == Icon::Link {
                line(&[(5.5, 8.0), (10.5, 8.0)]);
            } else {
                line(&[(10.0, 1.5), (6.0, 14.5)]);
            }
        }
        Icon::Document => {
            line(&[
                (9.5, 1.8),
                (3.5, 1.8),
                (3.5, 14.2),
                (12.5, 14.2),
                (12.5, 4.8),
                (9.5, 1.8),
                (9.5, 4.8),
                (12.5, 4.8),
            ]);
            line(&[(5.8, 8.0), (10.2, 8.0)]);
            line(&[(5.8, 11.0), (10.2, 11.0)]);
        }
        Icon::Windows => {
            frame(1.8, 5.2, 11.0, 13.8, 1.0);
            line(&[(1.8, 7.8), (11.0, 7.8)]);
            line(&[
                (4.6, 5.0),
                (4.6, 2.2),
                (14.2, 2.2),
                (14.2, 11.0),
                (11.2, 11.0),
            ]);
        }
        Icon::Folder => folder(),
        Icon::AddFolder => {
            folder();
            line(&[(8.0, 7.2), (8.0, 11.4)]);
            line(&[(5.9, 9.3), (10.1, 9.3)]);
        }
        Icon::Download => {
            line(&[(8.0, 2.0), (8.0, 10.0)]);
            line(&[(4.8, 7.0), (8.0, 10.2), (11.2, 7.0)]);
            line(&[(2.2, 10.5), (2.2, 13.8), (13.8, 13.8), (13.8, 10.5)]);
        }
        Icon::History => {
            arc(8.3, 8.0, 5.8, -160.0, 150.0);
            line(&[(2.2, 2.6), (2.7, 6.0), (6.0, 5.4)]);
            line(&[(8.3, 4.8), (8.3, 8.3), (10.8, 9.8)]);
        }
        Icon::Pause => {
            circle(8.0, 8.0, 6.3);
            line(&[(6.3, 5.6), (6.3, 10.4)]);
            line(&[(9.7, 5.6), (9.7, 10.4)]);
        }
        Icon::Trash => {
            line(&[(2.2, 4.0), (13.8, 4.0)]);
            line(&[(6.0, 3.8), (6.0, 1.9), (10.0, 1.9), (10.0, 3.8)]);
            line(&[(3.7, 4.2), (4.5, 14.2), (11.5, 14.2), (12.3, 4.2)]);
            line(&[(6.7, 6.8), (6.7, 11.5)]);
            line(&[(9.3, 6.8), (9.3, 11.5)]);
        }
        Icon::Restore => {
            line(&[(5.6, 2.4), (2.4, 5.6), (5.6, 8.8)]);
            line(&[(2.6, 5.6), (9.6, 5.6)]);
            arc(9.6, 9.6, 4.0, -90.0, 90.0);
            line(&[(9.6, 13.6), (5.0, 13.6)]);
        }
        Icon::Compare => {
            frame(1.8, 2.5, 6.4, 13.5, 0.8);
            frame(9.6, 2.5, 14.2, 13.5, 0.8);
            line(&[(3.4, 6.0), (4.8, 6.0)]);
            line(&[(11.2, 6.0), (12.6, 6.0)]);
            line(&[(11.2, 9.0), (12.6, 9.0)]);
        }
        Icon::Computer => {
            frame(1.8, 2.8, 14.2, 10.8, 1.0);
            line(&[(8.0, 10.8), (8.0, 13.4)]);
            line(&[(5.0, 13.6), (11.0, 13.6)]);
        }
        Icon::Open => {
            line(&[
                (7.0, 3.0),
                (2.5, 3.0),
                (2.5, 13.5),
                (13.0, 13.5),
                (13.0, 9.0),
            ]);
            line(&[(9.6, 2.4), (13.6, 2.4), (13.6, 6.4)]);
            line(&[(13.4, 2.6), (7.4, 8.6)]);
        }
        Icon::Copy => {
            frame(5.4, 5.4, 13.8, 13.8, 1.0);
            line(&[
                (10.6, 5.2),
                (10.6, 2.2),
                (2.2, 2.2),
                (2.2, 10.6),
                (5.2, 10.6),
            ]);
        }
        Icon::Sliders => {
            for (y, x) in [(3.5, 10.5), (8.0, 5.5), (12.5, 9.5)] {
                line(&[(1.8, y), (x - 1.8, y)]);
                line(&[(x + 1.8, y), (14.2, y)]);
                circle(x, y, 1.7);
            }
        }
        Icon::Keyboard => {
            frame(1.2, 3.8, 14.8, 12.2, 1.2);
            for x in [4.0, 6.7, 9.3, 12.0] {
                dot(x, 6.6, 0.75);
            }
            line(&[(4.8, 9.6), (11.2, 9.6)]);
        }
        Icon::Palette => {
            // the thumb's notch is at the lower right
            arc(8.0, 8.0, 6.3, 80.0, 360.0);
            arc(11.7, 8.6, 2.6, -10.0, 110.0);
            arc(9.7, 13.0, 2.0, 150.0, 290.0);
            for (x, y) in [(4.6, 8.4), (6.2, 5.0), (10.0, 5.0)] {
                dot(x, y, 1.0);
            }
        }
        Icon::Code => {
            line(&[(5.0, 4.2), (1.6, 8.0), (5.0, 11.8)]);
            line(&[(11.0, 4.2), (14.4, 8.0), (11.0, 11.8)]);
            line(&[(9.2, 3.0), (6.8, 13.0)]);
        }
        Icon::Lock => {
            frame(3.0, 7.2, 13.0, 14.0, 1.2);
            arc(8.0, 5.2, 3.2, 180.0, 360.0);
            line(&[(4.8, 5.2), (4.8, 7.0)]);
            line(&[(11.2, 5.2), (11.2, 7.0)]);
            line(&[(8.0, 9.6), (8.0, 11.6)]);
        }
        Icon::Person => {
            circle(8.0, 5.0, 3.0);
            arc(8.0, 14.2, 5.6, 180.0, 360.0);
            line(&[(2.4, 14.2), (13.6, 14.2)]);
        }
    }
}

/// An icon in the colour of the text, for a button or a check box.
pub(super) fn atom(icon: Icon) -> Atom<'static> {
    Atom::paint(vec2(14.0, 14.0), move |ui, args| {
        paint(ui.painter(), args.rect, icon, ui.visuals().text_color());
    })
}

/// A button with an icon before its text.
pub(super) fn button(icon: Icon, text: &str) -> Button<'_> {
    Button::new((atom(icon), text))
}

/// An icon on its own, `size` points wide.
pub(super) fn show(ui: &mut Ui, icon: Icon, size: f32, colour: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    paint(ui.painter(), rect, icon, colour);
}

/// The colour of "all is well".
pub(super) fn fine(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(0x6C, 0xC6, 0x8A)
    } else {
        Color32::from_rgb(0x1F, 0x85, 0x45)
    }
}

/// A line with an icon before its text, which may wrap.
pub(super) fn line(ui: &mut Ui, icon: Icon, colour: Color32, text: impl Into<egui::RichText>) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.spacing_mut().interact_size.y = 16.0;
        show(ui, icon, 15.0, colour);
        ui.add(egui::Label::new(text.into()).wrap());
    });
}

/// A framed part of the window, as wide as the window.
pub(super) fn card<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let edge = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(edge)
        .corner_radius(6.0)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
        .inner
}

/// The head of a part of the window: icon, title, and `right` at the end.
pub(super) fn head(ui: &mut Ui, icon: Icon, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let accent = ui.visuals().hyperlink_color;
        show(ui, icon, 17.0, accent);
        ui.strong(title);
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(2.0);
}

/// Every icon stays in its square, in any size.
#[cfg(test)]
#[test]
fn icons_stay_in_their_squares() {
    use Icon::*;
    let ctx = egui::Context::default();
    for icon in [
        Cloud, Check, Warning, Sync, Link, Unlink, Document, Windows, Folder, AddFolder, Download,
        History, Pause, Trash, Restore, Compare, Computer, Open, Copy, Sliders, Keyboard, Palette,
        Code, Person, Lock,
    ] {
        let square = Rect::from_min_size(egui::pos2(100.0, 100.0), vec2(32.0, 32.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let layer = egui::LayerId::background();
            let p = ui.ctx().layer_painter(layer);
            paint(&p, square, icon, Color32::BLACK);
            ui.ctx().graphics(|g| {
                let shapes = g.get(layer).unwrap();
                assert!(shapes.all_entries().len() > 0);
                for s in shapes.all_entries() {
                    let r = s.shape.visual_bounding_rect();
                    assert!(square.expand(1.0).contains_rect(r), "{icon:?}: {r:?}");
                }
            });
        });
        out.textures_delta.clear();
    }
}
