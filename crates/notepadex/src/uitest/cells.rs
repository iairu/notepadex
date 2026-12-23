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
