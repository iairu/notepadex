//! The fields of the status bar: a message too long for the first one, and
//! the texts of the others in every language.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use egui::epaint::Shape;

/// What rust-analyzer says of a file outside a Cargo project.
const FAILED: &str = "rust-analyzer failed: Failed to load workspaces.\n\n\
    Consider adding the `Cargo.toml` of the workspace to the \
    [`linkedProjects`](https://rust-analyzer.github.io/manual.html) setting.\r\n";

fn first_field(ui: &Ui) -> super::driver::Seen {
    ui.seen()
        .into_iter()
        .find(|s| s.value.starts_with("rust-analyzer failed"))
        .expect("the message is in the status bar")
}

/// The pixels of the status bar (the caret above it blinks).
fn bar(ui: &Ui) -> Vec<[u8; 4]> {
    let p = ui.picture();
    p.px[p.px.len() - 18 * p.size[0]..].to_vec()
}

#[test]
fn several_lines_are_one() {
    isolated("status_bar::several_lines_are_one", || {
        let file = work_dir().join("a.txt");
        std::fs::write(&file, "text\n").unwrap();
        let mut ui = Ui::sized(true, &[file], egui::vec2(1100.0, 700.0));
        ui.app().status_message = Some((FAILED.to_string(), f64::MAX));
        ui.settle();
        let field = first_field(&ui);
        assert!(!field.value.contains(['\n', '\r']), "{:?}", field.value);
        assert!(field.value.contains("workspaces. Consider adding"));
        let several = bar(&ui);
        ui.shot("status-bar");
        // drawn as the same text on one line is
        ui.app().status_message = Some((field.value.clone(), f64::MAX));
        ui.settle();
        // (a glyph elsewhere in the font's texture may round to one step more)
        let near = |(p, q): (&[u8; 4], &[u8; 4])| (0..4).all(|i| p[i].abs_diff(q[i]) <= 2);
        assert!(several.iter().zip(&bar(&ui)).all(near));
        // the whole of it is in the tooltip
        let shown = |ui: &Ui| ui.seen().iter().filter(|s| s.value == field.value).count();
        assert_eq!(shown(&ui), 1);
        ui.hover(field.rect.center());
        for _ in 0..4 {
            ui.frame();
        }
        assert_eq!(shown(&ui), 2);
        ui.shot("status-bar-tooltip");
    });
}

/// The texts drawn in the status bar, and where.
fn texts(ui: &Ui) -> Vec<(String, egui::Rect)> {
    fn collect(shape: &Shape, top: f32, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            Shape::Text(t) if t.pos.y > top => {
                let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                out.push((t.galley.text().to_string(), rect));
            }
            Shape::Vec(all) => all.iter().for_each(|s| collect(s, top, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &ui.h.output().shapes {
        collect(&s.shape, ui.size.y - 22.0, &mut out);
    }
    out
}

/// No text is longer than its field, where the next one would be drawn over
/// it: with an update that is downloaded, and much selected.
#[test]
fn every_language_fits() {
    isolated("status_bar::every_language_fits", || {
        let mut ui = Ui::sized(true, &[], egui::vec2(1400.0, 700.0));
        ui.app().doc().insert(&"some text\n".repeat(200_000));
        ui.app().doc().select_all();
        let server = crate::update::testing::offer(ui.app());
        ui.settle();
        let button = ui.seen().into_iter().find(|s| s.label == "Update");
        ui.click_at(button.expect("the button Update").rect.center());
        server.send_half();
        let started = std::time::Instant::now();
        while !ui.seen().iter().any(|s| s.label == "Update 50%") {
            assert!(started.elapsed() < super::secs(20), "no download");
            std::thread::sleep(std::time::Duration::from_millis(20));
            ui.settle();
        }
        let mut problems = Problems::default();
        for (name, file) in crate::native_lang::languages() {
            crate::native_lang::set(Some(file));
            ui.settle();
            let update = crate::said!("Update {}%", 50);
            let (seen, texts) = (ui.seen(), texts(&ui));
            problems.check(texts.iter().any(|(t, _)| *t == update), || {
                format!("{name}: no {update:?} in {texts:?}")
            });
            for (text, at) in texts {
                // (the first field cuts its text off itself)
                let field = seen
                    .iter()
                    .find(|s| s.label == text || s.value == text)
                    .filter(|s| s.rect.left() > 50.0);
                problems.check(
                    field.is_none_or(|f| at.right() <= f.rect.right() + 0.5),
                    || format!("{name}: {text:?} at {at:?} is not in {field:?}"),
                );
            }
            if ["slovak.xml", "turkish.xml"].contains(&file) {
                ui.shot(&format!("status-bar-{file}"));
            }
        }
        crate::native_lang::set(None);
        server.forget();
        problems.finish();
    });
}
