//! The toolbars above PDF files, pictures and the other views, in windows
//! that get narrower: no button is lost, cut off or over another.

use super::driver::{Seen, Ui};
use super::{isolated, work_dir, Problems};
use crate::resources::cmd::*;
use egui::accesskit::Role;
use egui::{vec2, Rect};
use std::path::{Path, PathBuf};

const WIDTHS: [f32; 9] = [
    1300.0, 1100.0, 1000.0, 900.0, 800.0, 700.0, 560.0, 460.0, 380.0,
];

fn write(name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = work_dir().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn sample(path: &str) -> Vec<u8> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    std::fs::read(crates.join(path)).unwrap()
}

fn open(file: &Path) -> Ui {
    Ui::sized(false, &[file.to_path_buf()], vec2(1700.0, 760.0))
}

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

/// What can be used in `bars`.
fn controls(ui: &Ui, bars: &[Rect]) -> Vec<Seen> {
    let mut seen = ui.seen();
    seen.retain(|s| {
        let role = matches!(
            s.role,
            Role::Button | Role::CheckBox | Role::ComboBox | Role::TextInput
        );
        role && bars.iter().any(|b| b.expand(1.0).contains(s.rect.center()))
    });
    seen
}

/// Looks at the bars in windows of all widths. `lines`: how many lines the
/// first bar has at least in the narrowest one.
fn look(ui: &mut Ui, name: &str, wrong: &mut Problems) {
    let shown = |ui: &mut Ui| crate::wrap_bar::shown(&ui.h.ctx);
    let bars = shown(ui);
    let all = controls(ui, &bars);
    wrong.check(all.len() > 1, || format!("{name}: no bar"));
    let mut last = 0.0;
    for width in WIDTHS {
        ui.resize(vec2(width, 760.0));
        let bars = shown(ui);
        let here = controls(ui, &bars);
        ui.shot(&format!("{name}-{width}"));
        wrong.check(here.len() == all.len(), || {
            let names = |all: &[Seen]| -> Vec<String> {
                all.iter()
                    .map(|s| format!("{}{}", s.label, s.value))
                    .collect()
            };
            let (now, before) = (names(&here), names(&all));
            format!("{name} {width}: {now:?} instead of {before:?}")
        });
        for (i, s) in here.iter().enumerate() {
            let inside = bars.iter().any(|b| b.expand(1.0).contains_rect(s.rect));
            wrong.check(inside, || {
                format!("{name} {width}: {:?} at {} sticks out", s.label, s.rect)
            });
            let r = s.rect.shrink(1.0);
            for o in here[..i].iter().filter(|o| o.rect.intersects(r)) {
                wrong.add(format!(
                    "{name} {width}: {:?} is over {:?}",
                    s.label, o.label
                ));
            }
        }
        let height: f32 = bars.iter().map(|b| b.height()).sum();
        wrong.check(height >= last, || {
            format!("{name} {width}: {height} high after {last}")
        });
        last = height;
    }
    // and back
    ui.resize(vec2(1700.0, 760.0));
    let now = shown(ui);
    wrong.check(now == bars, || format!("{name}: {now:?}, was {bars:?}"));
}

#[test]
fn of_a_pdf() {
    isolated("toolbars_wrap::of_a_pdf", || {
        let mut wrong = Problems::default();
        let mut ui = open(&write("report.pdf", crate::pdf_view::tests::report()));
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            ui.frame();
        }
        look(&mut ui, "pdf", &mut wrong);
        run(&mut ui, crate::pdf_view::CMD_PDF_EDIT);
        // with the colours and widths of a shape
        let seen = ui.seen();
        let tool = seen.iter().find(|s| s.label == "Rectangle").unwrap();
        ui.click_at(tool.rect.center());
        look(&mut ui, "pdf-edit", &mut wrong);
        wrong.finish();
    });
}

#[test]
fn of_pictures_and_bytes() {
    isolated("toolbars_wrap::of_pictures_and_bytes", || {
        let mut wrong = Problems::default();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(400, 300, image::Rgb([200, 30, 30]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut ui = open(&write("picture.png", png.into_inner()));
        look(&mut ui, "picture", &mut wrong);
        drop(ui);
        let mut ui = open(&write("bytes.txt", "0123456789\n".repeat(50)));
        run(&mut ui, crate::hex_view::CMD_VIEW_IN_HEX);
        look(&mut ui, "hex", &mut wrong);
        wrong.finish();
    });
}

#[test]
fn of_boards() {
    isolated("toolbars_wrap::of_boards", || {
        let mut wrong = Problems::default();
        let canvas = sample("nex-redraw/tests/sample.canvas");
        let mut ui = open(&write("a.canvas", canvas));
        look(&mut ui, "canvas", &mut wrong);
        drop(ui);
        let mut ui = open(&write("a.uxf", sample("nex-redraw/tests/sample.uxf")));
        look(&mut ui, "umlet", &mut wrong);
        drop(ui);
        let board = "---\n\nkanban-plugin: board\n\n---\n\n## To do\n\n- [ ] Milk\n";
        let mut ui = open(&write("board.md", board));
        look(&mut ui, "kanban", &mut wrong);
        wrong.finish();
    });
}

#[test]
fn of_comparisons() {
    isolated("toolbars_wrap::of_comparisons", || {
        let mut wrong = Problems::default();
        let long = "a_file_with_quite_a_long_name_of_its_own.txt";
        let new = write(long, "one\nTWO\nthree\n");
        let old = write("old.txt", "one\ntwo\nthree\n");
        let mut ui = open(&new);
        crate::compare::compare_with_file(ui.app(), old.clone());
        ui.settle();
        look(&mut ui, "compare", &mut wrong);
        drop(ui);

        let mut ui = open(&new);
        let files = crate::merge::Files {
            ours: new.clone(),
            theirs: write("theirs.txt", "one\n2\nthree\n"),
            base: old.clone(),
            result: work_dir().join("result.txt"),
        };
        crate::merge::open_files(ui.app(), &files).unwrap();
        ui.settle();
        look(&mut ui, "merge", &mut wrong);
        drop(ui);

        let sides = ["left", "right"].map(|side| {
            let dir = work_dir().join(side);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("a.txt"), side).unwrap();
            dir
        });
        let mut ui = open(&new);
        let ctx = ui.h.ctx.clone();
        crate::folder_compare::open(ui.app(), &ctx, &sides[0], &sides[1]);
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            ui.frame();
        }
        look(&mut ui, "folders", &mut wrong);
        wrong.finish();
    });
}

#[test]
fn of_huge_files() {
    isolated("toolbars_wrap::of_huge_files", || {
        let mut wrong = Problems::default();
        let mut ui = open(&write("huge.txt", "0123456789\n".repeat(5000)));
        run(&mut ui, crate::huge_view::CMD_ON_DEMAND);
        look(&mut ui, "huge", &mut wrong);
        run(&mut ui, IDM_SEARCH_REPLACE);
        look(&mut ui, "huge-replace", &mut wrong);
        wrong.finish();
    });
}

/// The same PDF in two views, one much narrower: each has its own lines, and
/// the window comes to rest.
#[test]
fn in_two_views() {
    isolated("toolbars_wrap::in_two_views", || {
        let mut ui = open(&write("report.pdf", crate::pdf_view::tests::report()));
        run(&mut ui, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            ui.frame();
        }
        ui.shot("two-views");
        let bars = crate::wrap_bar::shown(&ui.h.ctx);
        assert_eq!(bars.len(), 2, "{bars:?}");
        let mut wrong = Problems::default();
        for width in [1700.0, 1000.0, 2400.0] {
            ui.resize(vec2(width, 760.0));
            for _ in 0..40 {
                ui.frame();
            }
            let (bars, now) = (
                crate::wrap_bar::shown(&ui.h.ctx),
                ui.h.ctx.cumulative_pass_nr(),
            );
            ui.frame();
            wrong.check(crate::wrap_bar::shown(&ui.h.ctx) == bars, || {
                format!("{width}: the bars change")
            });
            let passes = ui.h.ctx.cumulative_pass_nr() - now;
            wrong.check(passes == 1, || {
                format!("{width}: {passes} passes for a frame")
            });
        }
        wrong.finish();
    });
}

/// The pens above a note that is drawn in, which are no such bar.
#[test]
fn of_handwriting() {
    isolated("toolbars_wrap::of_handwriting", || {
        let mut wrong = Problems::default();
        let mut ui = open(&write("note.md", "# A note\n\nText\n"));
        ui.app().live_markdown.set_all(true);
        ui.settle();
        run(&mut ui, crate::ink::CMD_HANDWRITING);
        let pens = |ui: &Ui| -> Vec<Seen> {
            let mut seen = ui.seen();
            let first = seen.iter().position(|s| s.label == "Pen").expect("a pen");
            let last = seen.iter().position(|s| s.label.starts_with("Redo ("));
            let done = seen.iter().find(|s| s.label == "Done").cloned();
            let mut pens = seen.split_off(first);
            pens.truncate(last.expect("Redo") + 1 - first);
            pens.extend(done);
            pens
        };
        let all = pens(&ui).len();
        for width in WIDTHS.into_iter().chain([300.0]) {
            ui.resize(vec2(width, 760.0));
            ui.shot(&format!("handwriting-{width}"));
            let here = pens(&ui);
            let below = ui.app().tab().view.screen_rect.unwrap().top();
            for s in here.iter().filter(|s| s.rect.bottom() > below) {
                wrong.add(format!("{width}: the text is over {}", s.label));
            }
            wrong.check(here.len() == all, || {
                format!("{width}: {} of {all}", here.len())
            });
            for (i, s) in here.iter().enumerate() {
                wrong.check(s.rect.left() >= 0.0 && s.rect.right() <= width, || {
                    format!("{width}: {} sticks out", s.label)
                });
                let r = s.rect.shrink(1.0);
                for o in here[..i].iter().filter(|o| o.rect.intersects(r)) {
                    wrong.add(format!("{width}: {} is over {}", s.label, o.label));
                }
            }
        }
        wrong.finish();
    });
}
