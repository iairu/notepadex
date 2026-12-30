//! Ctrl+C on an open picture copies it as a picture ([`crate::image_view`]).

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::IDM_EDIT_COPY;
use egui::{pos2, Event};
use std::time::{Duration, Instant};

/// The size of the picture that `ask` puts on the clipboard, if any.
fn copied(ui: &mut Ui, ask: impl Fn(&mut Ui)) -> Option<[usize; 2]> {
    ui.copied_picture = None;
    ui.clipboard.clear();
    ask(ui);
    let began = Instant::now();
    while ui.copied_picture.is_none() && began.elapsed() < Duration::from_secs(3) {
        ui.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ui.clipboard, "", "no text is copied");
    ui.copied_picture.as_ref().map(|i| i.resolution())
}

fn ctrl_c(ui: &mut Ui) {
    ui.h.event(Event::Copy);
    ui.settle();
}

#[test]
fn ctrl_c_copies_the_open_picture() {
    isolated("image_copy::ctrl_c_copies_the_open_picture", || {
        let (png, txt) = (work_dir().join("a.png"), work_dir().join("b.txt"));
        // larger than the tab: all of it is copied, not what shows
        let colour = image::Rgba([9, 99, 200, 255]);
        image::RgbaImage::from_pixel(2000, 1500, colour)
            .save(&png)
            .unwrap();
        std::fs::write(&txt, "words").unwrap();
        let mut ui = Ui::sized(false, &[png, txt], egui::vec2(1000.0, 700.0));
        ui.app().activate(0);
        ui.settle();
        let whole = Some([2000, 1500]);
        assert_eq!(copied(&mut ui, ctrl_c), whole, "just opened");
        let pixel = ui.copied_picture.as_ref().unwrap().pixels()[0];
        assert_eq!(pixel, egui::Color32::from_rgb(9, 99, 200));

        ui.click_at(pos2(500.0, 400.0));
        ui.settle();
        assert_eq!(copied(&mut ui, ctrl_c), whole, "clicked");

        assert!(ui.app().command_enabled(IDM_EDIT_COPY));
        let menu = |ui: &mut Ui| {
            ui.app().pending_commands.push(IDM_EDIT_COPY);
            ui.settle();
        };
        assert_eq!(copied(&mut ui, menu), whole, "Edit > Copy");

        // the file list has the keyboard until the editor is asked for
        let elsewhere = egui::Id::unique("elsewhere");
        ui.h.ctx.memory_mut(|m| m.request_focus(elsewhere));
        ui.app().tab().view.focus = true;
        ui.settle();
        assert_eq!(copied(&mut ui, ctrl_c), whole, "given the keyboard");

        // a text is still copied as text
        ui.app().activate(1);
        ui.app().tab().view.focus = true;
        ui.settle();
        ui.app().doc().select_all();
        ui.copied_picture = None;
        ctrl_c(&mut ui);
        assert_eq!(ui.clipboard, "words");
        assert!(ui.copied_picture.is_none());

        // and so are the bytes of a picture shown as text
        ui.app().activate(0);
        let id = ui.app().tabs[0].id;
        ui.app().images.as_text.insert(id);
        ui.settle();
        assert!(!crate::image_view::active(ui.app()));
    });
}
