//! Preferences > Background Image: the picture is behind the text, in its
//! corner, and is only drawn, not made again, while the text is edited.

use super::driver::Ui;
use crate::backdrop::{EDITOR, PAGE, TERMINAL};
use egui::{vec2, Key, Modifiers};
use std::path::Path;
use std::time::{Duration, Instant};

/// A red disc in a transparent square.
fn disc(file: &Path, side: u32) {
    let r = side as f32 / 2.0;
    image::RgbaImage::from_fn(side, side, |x, y| {
        let d = vec2(x as f32 + 0.5 - r, y as f32 + 0.5 - r).length();
        image::Rgba([230, 30, 30, if d < r * 0.9 { 255 } else { 0 }])
    })
    .save(file)
    .unwrap();
}

/// Points that are redder than the editor's background, and their middle.
fn red(ui: &Ui) -> (usize, egui::Vec2) {
    let p = ui.picture();
    let mut sum = egui::Vec2::ZERO;
    let mut n = 0;
    for (i, [r, g, b, _]) in p.px.iter().map(|p| p.map(i32::from)).enumerate() {
        if r > g + 25 && r > b + 25 && (g - b).abs() < 12 {
            sum += vec2((i % p.size[0]) as f32, (i / p.size[0]) as f32);
            n += 1;
        }
    }
    (n, sum / n.max(1) as f32)
}

fn set(ui: &mut Ui, file: &Path) {
    let page = ui.app().dialogs.preference_page_mut(PAGE);
    page.set_text(EDITOR.path, file.display().to_string());
}

/// Frames until the picture is there, or is said to be none.
fn wait(ui: &mut Ui, there: bool) {
    let started = Instant::now();
    loop {
        ui.settle();
        if ui.app().settings.backdrop.is_some() == there {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_picture_behind_the_text() {
    super::isolated("backdrop::a_picture_behind_the_text", || {
        let dir = super::work_dir();
        let text: String = (0..200).map(|i| format!("let item_{i} = {i};\n")).collect();
        let file = dir.join("a.txt");
        std::fs::write(&file, text).unwrap();
        let picture = dir.join("disc.png");
        disc(&picture, 200);
        let size = vec2(1000.0, 700.0);
        let mut ui = Ui::sized(false, &[file], size);
        assert!(ui.app().settings.backdrop.is_none());
        let before = red(&ui).0;

        set(&mut ui, &picture);
        let page = ui.app().dialogs.preference_page_mut(PAGE);
        page.sliders.insert(EDITOR.opacity.into(), 40.0);
        wait(&mut ui, true);
        ui.settle();
        ui.shot("backdrop-corner");
        let (n, at) = red(&ui);
        // the disc has 25,000 points; text may stand over some
        assert!((22_000..28_000).contains(&(n - before)), "{n} {before}");
        assert!(at.x > size.x * 0.75 && at.y > size.y * 0.6, "{at:?}");

        // typing, the caret and scrolling: the same texture
        let texture = format!("{:?}", ui.app().settings.backdrop);
        ui.type_text("x");
        ui.key(Modifiers::NONE, Key::ArrowDown);
        ui.key(Modifiers::NONE, Key::PageDown);
        ui.settle();
        assert_eq!(format!("{:?}", ui.app().settings.backdrop), texture);
        // it stays where it is, also on the line of the caret
        let (m, now) = red(&ui);
        ui.shot("backdrop-current-line");
        assert!(
            m.abs_diff(n) < 1500 && (now - at).length() < 5.0,
            "{m} {now:?}"
        );

        let page = ui.app().dialogs.preference_page_mut(PAGE);
        page.selected.insert(EDITOR.corner.into(), 3);
        ui.settle();
        let (_, now) = red(&ui);
        assert!(now.x < size.x * 0.4 && now.y < size.y * 0.5, "{now:?}");

        // the caret's line goes through it, and leaves no gap in it
        let page = ui.app().dialogs.preference_page_mut(PAGE);
        page.selected.insert(EDITOR.corner.into(), 4);
        ui.settle();
        let away = red(&ui).0;
        ui.click_at(egui::pos2(size.x * 0.6, size.y * 0.55));
        ui.settle();
        ui.shot("backdrop-caret-line");
        let across = red(&ui).0;
        assert!(across.abs_diff(away) < 1000, "{across} of {away}");

        // no picture any more
        set(&mut ui, Path::new(""));
        ui.settle();
        assert!(ui.app().settings.backdrop.is_none());
        assert!(red(&ui).0 < before + 1000);
    });
}

#[test]
fn the_page_says_what_is_wrong() {
    super::isolated("backdrop::the_page_says_what_is_wrong", || {
        let dir = super::work_dir();
        let picture = dir.join("disc.png");
        disc(&picture, 300);
        let mut ui = Ui::sized(false, &[], vec2(1100.0, 800.0));
        let page = crate::dialogs::PREFERENCE_PAGES
            .iter()
            .position(|(t, _)| *t == PAGE)
            .unwrap();
        ui.app().dialogs.open_preference(page, None, 0.0);
        ui.settle();
        set(&mut ui, &dir.join("none.png"));
        let started = Instant::now();
        let status = loop {
            ui.settle();
            std::thread::sleep(Duration::from_millis(50));
            let page = ui.app().dialogs.preference_page(PAGE);
            let status = page.text(EDITOR.status).to_string();
            if status.contains("not shown") {
                break status;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{status}");
        };
        assert!(status.len() > "The picture is not shown: ".len());
        ui.shot("backdrop-page-wrong");
        set(&mut ui, &picture);
        wait(&mut ui, true);
        ui.settle();
        assert_eq!(
            ui.app().dialogs.preference_page(PAGE).text(EDITOR.status),
            ""
        );
        ui.shot("backdrop-page");
        // Clear
        let clear = ui.seen().into_iter().find(|s| s.label == "Clear").unwrap();
        ui.click_at(clear.rect.center());
        ui.settle();
        assert_eq!(ui.app().dialogs.preference_page(PAGE).text(EDITOR.path), "");
        assert!(ui.app().settings.backdrop.is_none());
    });
}

#[cfg(unix)]
#[test]
fn a_picture_of_its_own_behind_the_terminal() {
    super::isolated("backdrop::a_picture_of_its_own_behind_the_terminal", || {
        let dir = super::work_dir();
        let picture = dir.join("disc.png");
        disc(&picture, 120);
        let size = vec2(1000.0, 700.0);
        let mut ui = Ui::sized(true, &[], size);
        let page = ui.app().dialogs.preference_page_mut(PAGE);
        page.set_text(TERMINAL.path, picture.display().to_string());
        page.sliders.insert(TERMINAL.opacity.into(), 60.0);
        // it is not read before there is a terminal
        ui.settle();
        std::thread::sleep(Duration::from_millis(300));
        ui.settle();
        let read = |ui: &mut Ui| ui.app().backdrops[1].is_ready();
        assert!(!read(&mut ui));
        let before = red(&ui).0;

        let ctx = ui.h.ctx.clone();
        crate::terminal::start_shell(ui.app(), &ctx, dir.clone(), &["/bin/sh"]);
        let started = Instant::now();
        while !read(&mut ui) {
            ui.frame();
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(20));
        }
        crate::terminal::type_there(ui.app(), "seq 1 40\r");
        while !crate::terminal::shown_text(ui.app()).contains("39\n40") {
            ui.frame();
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(20));
        }
        ui.frame();
        ui.shot("backdrop-terminal");
        // in the corner of the terminal, and not in the editor
        let (n, at) = red(&ui);
        assert!((7_500..10_500).contains(&(n - before)), "{n} {before}");
        assert!(at.x > size.x * 0.8 && at.y > size.y * 0.75, "{at:?}");
        assert!(ui.app().settings.backdrop.is_none());

        let page = ui.app().dialogs.preference_page_mut(PAGE);
        page.set_text(TERMINAL.path, "");
        ui.frame();
        ui.frame();
        assert!(!read(&mut ui));
        assert!(red(&ui).0 < before + 1000);
    });
}
