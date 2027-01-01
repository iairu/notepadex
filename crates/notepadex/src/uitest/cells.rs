//! A notebook's outputs under its cells: a plot, and a long output that a
//! click shows in full.

use super::driver::Ui;
use egui::{vec2, Pos2};

fn notebook() -> std::path::PathBuf {
    use base64::Engine;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(300, 200, image::Rgb([200, 30, 30]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let long: String = (0..100).map(|i| format!("row {i}\n")).collect();
    let cell = |source: &str, output: serde_json::Value| {
        serde_json::json!({
            "cell_type": "code", "execution_count": 1, "metadata": {},
            "outputs": [output], "source": [source]
        })
    };
    let nb = serde_json::json!({
        "cells": [
            cell("plot()", serde_json::json!({
                "output_type": "display_data", "metadata": {},
                "data": { "image/png": png, "text/plain": ["<Figure>"] }
            })),
            cell("print()", serde_json::json!({
                "output_type": "stream", "name": "stdout", "text": long
            })),
        ],
        "metadata": { "language_info": { "name": "python", "file_extension": ".py" } },
        "nbformat": 4, "nbformat_minor": 4
    });
    let file = super::work_dir().join("plots.ipynb");
    std::fs::write(&file, nb.to_string()).unwrap();
    file
}

fn rows(ui: &mut Ui) -> usize {
    ui.app().tabs[0].view.layout.as_ref().unwrap().1.rows()
}

/// Where row `row` of the text is on the screen.
fn at_row(ui: &mut Ui, row: usize) -> Pos2 {
    let view = &ui.app().tabs[0].view;
    let r = view.text_rect.unwrap();
    // unscrolled: the text starts at the top of its area
    r.left_top() + vec2(80.0, (row as f32 + 0.5) * view.note_room.row_h)
}

#[test]
fn plot_and_long_output() {
    super::isolated("cells::plot_and_long_output", || {
        let mut ui = Ui::sized(true, &[notebook()], vec2(1000.0, 1400.0));
        // the plot is drawn, at its own size
        let picture = ui.picture();
        let red = picture
            .px
            .iter()
            .filter(|p| p[0] == 200 && p[1] == 30 && p[2] == 30)
            .count();
        assert!((59_000..=60_400).contains(&red), "{red} pixels of the plot");

        let before = rows(&mut ui);
        let toggle = {
            let app = ui.app();
            let view = &app.tabs[0].view;
            let lay = view.layout.as_ref().unwrap().1.clone();
            let (&line, a) = view
                .plugin
                .as_ref()
                .unwrap()
                .annotations
                .iter()
                .next_back()
                .unwrap();
            lay.row_of_line(line) + 1 + a.toggle.unwrap()
        };
        let caret = ui.app().doc().sel;
        let pos = at_row(&mut ui, toggle);
        ui.click_at(pos);
        ui.settle();
        assert_eq!(rows(&mut ui), before + 60);
        assert_eq!(ui.app().doc().sel, caret);

        // the menu command cuts it again, for the caret's cell
        let end = ui.app().doc().len_chars();
        ui.app().tabs[0].doc.set_caret(end, false);
        let ctx = ui.h.ctx.clone();
        crate::repl::run(ui.app(), &ctx, crate::repl::CMD_REPL_EXPAND);
        ui.settle();
        assert_eq!(rows(&mut ui), before);
    });
}

/// The middle of the button beside the box `n` from the top.
fn run_button(ui: &mut Ui, n: usize) -> Pos2 {
    use crate::repl::fields::FieldSpot;
    let look = |ui: &mut Ui| -> Vec<FieldSpot> { ui.app().tabs[0].view.cell_spots.clone() };
    let s = look(ui)[n];
    s.rect.left_top() + vec2(-14.0, s.row_h / 2.0)
}

/// Each cell is a box in the text with a button beside it, and cells are
/// added with a click. What is typed goes to the notebook.
#[test]
fn cells_are_fields() {
    super::isolated("cells::cells_are_fields", || {
        for dark in [false, true] {
            let code = [
                "%matplotlib inline\nimport os, abc\nprint(os, abc)",
                "for i in range(2):\n    print('Matplotlib', i)",
                "6 * 7",
            ];
            let file = super::python_env::notebook(&super::work_dir(), &code);
            let mut ui = Ui::sized(dark, &[file], vec2(900.0, 560.0));
            ui.settle();
            let markers = |ui: &mut Ui| {
                let drawn = ui.app().tabs[0].view.cells.clone().unwrap();
                (drawn.boxes.len(), drawn.markers.len())
            };
            // the caret is on the first marker, which shows as text
            assert_eq!(markers(&mut ui), (3, 2));
            // `%matplotlib inline` is no mistake
            let under: Vec<_> = ui.app().tabs[0].view.lsp.underlined().cloned().collect();
            assert!(under.is_empty(), "{under:?}");
            let at = run_button(&mut ui, 1) + vec2(60.0, 0.0);
            ui.click_at(at);
            ui.settle();
            assert_eq!(markers(&mut ui), (3, 3));
            ui.shot(if dark { "cells_dark" } else { "cells_light" });

            // a cell under the second, with the caret in it
            let s = ui.app().tabs[0].view.cell_spots[1];
            ui.hover(s.rect.center());
            ui.frame();
            ui.click_at(egui::pos2(
                s.rect.right() - 60.0,
                s.rect.top() - s.row_h / 2.0,
            ));
            ui.settle();
            let before = ui.keyboard();
            ui.type_text("x = 1");
            ui.settle();
            let text = ui.app().tabs[0].doc.text();
            let after = ui.keyboard();
            assert!(
                text.contains("i)\n\n# %%\nx = 1\n\n# %%\n6 * 7"),
                "{text}\nbefore: {before}\nafter: {after}"
            );
            // and one at the end
            let s = ui.app().tabs[0].view.cell_spots[3];
            ui.hover(s.rect.center());
            ui.frame();
            ui.click_at(egui::pos2(
                s.rect.right() - 20.0,
                s.rect.top() - s.row_h / 2.0,
            ));
            ui.settle();
            ui.type_text("Done");
            ui.settle();
            let doc = &ui.app().tabs[0].doc;
            let json: serde_json::Value =
                serde_json::from_slice(&doc.format.as_ref().unwrap().to_file(doc).unwrap())
                    .unwrap();
            let cells = json["cells"].as_array().unwrap();
            assert_eq!(cells.len(), 5);
            assert_eq!(cells[2]["source"][0], "x = 1");
            assert_eq!(cells[4]["cell_type"], "markdown");
            assert_eq!(cells[4]["source"][0], "Done");
        }
    });
}

/// The button runs its cell and leaves the caret where it is.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_button_runs_its_cell() {
    super::isolated("cells::the_button_runs_its_cell", || {
        if nex_kernel::kernelspec::builtins()
            .iter()
            .all(|k| k.language != "python")
        {
            return;
        }
        let file = super::python_env::notebook(&super::work_dir(), &["1 + 1", "print(6 * 7)"]);
        let mut ui = Ui::sized(true, &[file], vec2(900.0, 560.0));
        ui.settle();
        let at = run_button(&mut ui, 1);
        ui.click_at(at);
        super::python_env::until(&mut ui, "42", |ui| {
            let doc = &ui.app().tabs[0].doc;
            let bytes = doc.format.as_ref().unwrap().to_file(doc).unwrap();
            String::from_utf8(bytes).unwrap().contains("42")
        });
        assert_eq!(ui.app().tabs[0].doc.sel.caret, 0);
        ui.settle();
        ui.shot("cells_run");
    });
}
