//! Pictures and pages of a PDF cropped with the pointer and the keyboard
//! ([`crate::crop`]).

use super::driver::{Seen, Ui};
use super::{isolated, work_dir};
use crate::pdf_view::reader::Doc;
use egui::accesskit::Role;
use egui::{pos2, vec2, Key, Modifiers, PointerButton, Pos2, Rect};
use std::time::{Duration, Instant};

fn all(ui: &Ui, role: Role, label: &str) -> Vec<Seen> {
    let mut seen = ui.seen();
    seen.retain(|s| s.role == role && s.label == label);
    seen
}

fn find(ui: &Ui, role: Role, label: &str) -> Rect {
    match &all(ui, role, label)[..] {
        [] => panic!("no {role:?} {label:?}"),
        [first, ..] => first.rect,
    }
}

fn press(ui: &mut Ui, label: &str) {
    let at = find(ui, Role::Button, label).center();
    ui.click_at(at);
}

fn drag(ui: &mut Ui, from: Pos2, to: Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    ui.hover(from);
    ui.h.event(button(from, true));
    ui.frame();
    for k in 1..=5 {
        ui.hover(from + (to - from) * (k as f32 / 5.0));
    }
    ui.h.event(button(to, false));
    ui.settle();
}

/// Waits until `done`, some seconds at the most.
fn wait(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        ui.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    ui.settle();
}

fn command(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

/// The picture that the document holds.
fn held(ui: &mut Ui) -> image::DynamicImage {
    image::load_from_memory(&ui.app().tab().doc.to_bytes()).unwrap()
}

fn is_of(size: (u32, u32)) -> impl Fn(&mut Ui) -> bool {
    move |ui| {
        let i = held(ui);
        (i.width(), i.height()) == size
    }
}

const FRAME: &str = "Crop frame";

#[test]
fn a_picture() {
    isolated("cropping::a_picture", || {
        let path = work_dir().join("photo.png");
        // a drawing with white around it
        let photo = image::RgbaImage::from_fn(400, 300, |x, y| {
            match (100..300).contains(&x) && (50..250).contains(&y) {
                true => image::Rgba([(x / 2) as u8, y as u8, 120, 255]),
                false => image::Rgba([255; 4]),
            }
        });
        photo.save(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        // it would damage the bytes
        std::fs::write(
            work_dir().join(".editorconfig"),
            "root = true\n[*]\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n",
        )
        .unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&path), vec2(1000.0, 700.0));
        wait(&mut ui, "it opens", |ui| {
            !all(ui, Role::Button, "Crop").is_empty()
        });

        // Esc leaves it as it is
        press(&mut ui, "Crop");
        let at = find(&ui, Role::Image, FRAME);
        assert_eq!(at.size(), vec2(400.0, 300.0), "shown pixel by pixel");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(all(&ui, Role::Image, FRAME).is_empty());
        assert!(!ui.app().tab().doc.is_dirty());

        // a frame dragged over it, moved with the keys, and Enter
        press(&mut ui, "Crop");
        let at = find(&ui, Role::Image, FRAME);
        drag(
            &mut ui,
            at.min + vec2(120.0, 60.0),
            at.min + vec2(220.0, 140.0),
        );
        ui.shot("crop-picture");
        ui.key(Modifiers::SHIFT, Key::ArrowRight);
        ui.key(Modifiers::NONE, Key::ArrowUp);
        // its right side, taken in the middle
        drag(
            &mut ui,
            at.min + vec2(230.0, 99.0),
            at.min + vec2(250.0, 99.0),
        );
        // Ctrl+C has what is in the frame
        ui.copied_picture = None;
        ui.h.event(egui::Event::Copy);
        wait(&mut ui, "copied", |ui| ui.copied_picture.is_some());
        let copied = ui.copied_picture.as_ref().unwrap();
        assert_eq!(copied.resolution(), [120, 80]);
        ui.key(Modifiers::NONE, Key::Enter);
        wait(&mut ui, "cropped", is_of((120, 80)));
        assert!(all(&ui, Role::Image, FRAME).is_empty());
        let want = image::imageops::crop_imm(&photo, 130, 59, 120, 80).to_image();
        assert_eq!(held(&mut ui).into_rgba8(), want);
        assert!(ui.app().tab().doc.is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), original, "not saved yet");
        assert!(crate::image_view::active(ui.app()), "it still shows");
        ui.shot("crop-picture-done");

        // Undo and Redo
        ui.key(Modifiers::COMMAND, Key::Z);
        wait(&mut ui, "undone", is_of((400, 300)));
        assert_eq!(ui.app().tab().doc.to_bytes(), original);
        assert!(!ui.app().tab().doc.is_dirty());
        ui.key(Modifiers::COMMAND, Key::Y);
        wait(&mut ui, "again", is_of((120, 80)));

        // a command for text does not reach the bytes
        let before = ui.app().tab().doc.to_bytes();
        command(&mut ui, crate::resources::cmd::IDM_EDIT_DUP_LINE);
        assert_eq!(ui.app().tab().doc.to_bytes(), before);

        // saved as it is
        command(&mut ui, crate::resources::cmd::IDM_FILE_SAVE);
        wait(&mut ui, "saved", |ui| !ui.app().tab().doc.is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        ui.key(Modifiers::COMMAND, Key::Z);
        wait(&mut ui, "undone after saving", is_of((400, 300)));

        // without the white, in a square
        press(&mut ui, "Crop");
        press(&mut ui, "Fit to Content");
        ui.settle();
        ui.shot("crop-picture-fit");
        press(&mut ui, "Apply Crop");
        wait(&mut ui, "fitted", is_of((200, 200)));

        // read-only: nothing changes
        press(&mut ui, "Crop");
        let at = find(&ui, Role::Image, FRAME);
        drag(
            &mut ui,
            at.min + vec2(20.0, 20.0),
            at.min + vec2(90.0, 90.0),
        );
        ui.app().tab().view.read_only = true;
        press(&mut ui, "Apply Crop");
        assert!(ui.message().unwrap().contains("read-only"));
        assert!(is_of((200, 200))(&mut ui));
    });
}

#[test]
fn an_svg() {
    isolated("cropping::an_svg", || {
        let path = work_dir().join("logo.svg");
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\">\r\n\
                   <circle cx=\"50\" cy=\"50\" r=\"40\" fill=\"teal\"/>\r\n</svg>\r\n";
        std::fs::write(&path, svg).unwrap();
        let mut ui = Ui::sized(true, std::slice::from_ref(&path), vec2(1000.0, 700.0));
        wait(&mut ui, "it opens", |ui| {
            !all(ui, Role::Button, "Crop").is_empty()
        });
        press(&mut ui, "Crop");
        let at = find(&ui, Role::Image, FRAME);
        // its right side, to the middle
        drag(&mut ui, at.right_center(), at.center());
        press(&mut ui, "Apply Crop");
        wait(&mut ui, "cropped", |ui| ui.text().contains("viewBox"));
        let text = ui.text();
        assert!(text.contains("viewBox=\"0 0 100 100\""), "{text}");
        assert!(text.contains("width=\"100\" height=\"100\""), "{text}");
        assert!(crate::image_view::active(ui.app()));
        ui.shot("crop-svg-done");
        ui.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(ui.app().tab().doc.to_bytes(), svg.as_bytes());
    });
}

fn sizes(ui: &mut Ui) -> Vec<(f32, f32)> {
    Doc::open(ui.app().tab().doc.to_bytes()).unwrap().sizes
}

/// Waits for the pages to be drawn, on their threads.
fn drawn(ui: &mut Ui) {
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(20));
        ui.frame();
    }
}

#[test]
fn pages_of_a_pdf() {
    isolated("cropping::pages_of_a_pdf", || {
        use crate::pdf_view::*;
        let path = work_dir().join("report.pdf");
        let original = crate::pdf_view::tests::report();
        std::fs::write(&path, &original).unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&path), vec2(1300.0, 860.0));
        drawn(&mut ui);
        let whole = sizes(&mut ui);

        // one page, with the pointer
        command(&mut ui, CMD_PDF_FIT_PAGE);
        drawn(&mut ui);
        press(&mut ui, "Crop");
        let at = find(&ui, Role::Image, FRAME);
        let k = at.width() / whole[0].0;
        let part = Rect::from_min_size(pos2(50.0, 40.0), vec2(400.0, 300.0));
        let screen = |p: Pos2| at.min + p.to_vec2() * k;
        drag(&mut ui, screen(part.min), screen(part.max));
        drawn(&mut ui);
        ui.shot("crop-pdf");
        press(&mut ui, "Apply Crop");
        drawn(&mut ui);
        ui.shot("crop-pdf-done");
        let now = sizes(&mut ui);
        assert!(
            (vec2(now[0].0, now[0].1) - part.size()).length() < 2.0,
            "{now:?}"
        );
        assert_eq!(now[1..], whole[1..]);
        assert!(all(&ui, Role::Image, FRAME).is_empty());
        // (the tools were not open before)
        assert!(all(&ui, Role::Button, "Done").is_empty());
        ui.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(sizes(&mut ui), whole);

        // all of them, to the text of the first; Esc before
        press(&mut ui, "Crop");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(all(&ui, Role::Image, FRAME).is_empty());
        press(&mut ui, "Crop");
        press(&mut ui, "Fit to Content");
        drawn(&mut ui);
        let every = find(&ui, Role::RadioButton, "All Pages").center();
        ui.click_at(every);
        ui.shot("crop-pdf-all");
        ui.key(Modifiers::NONE, Key::Enter);
        let said = ui.message().unwrap_or_default();
        assert!(said.contains("1 page is too small"), "{said:?}");
        drawn(&mut ui);
        let now = sizes(&mut ui);
        for (a, b) in now.iter().zip(&whole).take(2) {
            assert!(a.0 < b.0 && a.1 < b.1, "{now:?}");
        }
        // the last one lies on its side: less would be left than nothing
        assert_eq!(now[2], whole[2]);
        ui.shot("crop-pdf-all-done");

        // the fields that were cut off are not shown beside the page
        assert_eq!(all(&ui, Role::TextInput, "Your name").len(), 1);
        assert!(all(&ui, Role::TextInput, "notes").is_empty());

        // a frame begun on another page: that above the one with the frame
        press(&mut ui, "Crop");
        let large = find(&ui, Role::Image, FRAME);
        let above = pos2(large.center().x, large.top() - 80.0);
        drag(&mut ui, above, above + vec2(60.0, 40.0));
        let small = find(&ui, Role::Image, FRAME);
        assert!(small.bottom() < large.top(), "{small:?} {large:?}");
        ui.shot("crop-pdf-other-page");
        ui.key(Modifiers::NONE, Key::Escape);

        // all is back, and it is saved
        command(&mut ui, CMD_PDF_UNCROP);
        assert_eq!(sizes(&mut ui), whole);
        command(&mut ui, crate::resources::cmd::IDM_FILE_SAVE);
        wait(&mut ui, "saved", |ui| !ui.app().tab().doc.is_dirty());
        assert!(std::fs::read(&path).unwrap().starts_with(&original));

        // from the thumbnails, for two of three pages
        command(&mut ui, CMD_PDF_THUMBNAILS);
        drawn(&mut ui);
        let page = |ui: &Ui, n: usize| find(ui, Role::Button, &format!("Page {n}")).center();
        let first = page(&ui, 1);
        ui.click_at(first);
        let second = page(&ui, 2);
        ui.hover(second);
        for pressed in [true, false] {
            let click = egui::Event::PointerButton {
                pos: second,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::SHIFT,
            };
            ui.h.event_modifiers(click, Modifiers::SHIFT);
        }
        ui.settle();
        ui.press_at(second, PointerButton::Secondary);
        ui.settle();
        press(&mut ui, "Crop Pages… (2)");
        drawn(&mut ui);
        find(&ui, Role::RadioButton, "Selected Pages (2)");
        let at = find(&ui, Role::Image, FRAME);
        drag(
            &mut ui,
            at.left_center(),
            at.left_center() + vec2(60.0, 0.0),
        );
        ui.shot("crop-pdf-selected");
        press(&mut ui, "Apply Crop");
        let now = sizes(&mut ui);
        assert!(now[0].0 < whole[0].0 && now[1].0 < whole[1].0, "{now:?}");
        assert_eq!(now[2], whole[2]);
    });
}
