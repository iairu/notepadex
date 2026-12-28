//! Sharp at every scale: each pixel of a letter and of an icon is one pixel of
//! the screen. One that lies between two pixels, or that is a little larger or
//! smaller than one, is blurred.

use super::driver::Ui;
use super::Problems;
use crate::resources::cmd::IDM_VIEW_FUNC_LIST;
use egui::epaint::Primitive;
use egui::{vec2, TextureId, Vec2};
use std::collections::BTreeMap;

/// The window, in pixels.
const WINDOW: Vec2 = vec2(1600.0, 1000.0);

/// What Windows offers, what its "Custom scaling" and Interface Zoom make of
/// it, and an interface that is made smaller.
const SCALES: [f32; 12] = [
    0.8, 0.9, 1.0, 1.1, 1.25, 1.35, 1.5, 1.65, 1.75, 2.0, 2.25, 3.0,
];

/// How many letters and icons there are, and those that are not on the
/// pixels: which texture, and how it lies.
fn look(ui: &Ui, scale: f32) -> (usize, BTreeMap<String, usize>) {
    let ctx = &ui.h.ctx;
    // round dots come from a few sizes in the texture of the letters
    ctx.tessellation_options_mut(|o| o.prerasterized_discs = false);
    let mut drawn = 0;
    let mut wrong = BTreeMap::new();
    for p in ctx.tessellate(ui.h.output().shapes.clone(), scale) {
        let Primitive::Mesh(mesh) = p.primitive else {
            continue;
        };
        let textures = ctx.tex_manager();
        let textures = textures.read();
        let Some(meta) = textures.meta(mesh.texture_id) else {
            continue;
        };
        let size = vec2(meta.resolution[0] as f32, meta.resolution[1] as f32);
        for t in mesh.indices.as_chunks::<3>().0 {
            let v = t.map(|i| mesh.vertices[i as usize]);
            for axis in 0..2 {
                let at = |i: usize| {
                    let texel = v[i].uv.to_vec2() * size;
                    (v[i].pos[axis] * scale, texel[axis])
                };
                let (a, b) = (at(0), if at(0).1 == at(1).1 { at(2) } else { at(1) });
                // one colour of the texture, and not a picture
                if (a.1 - b.1).abs() < 0.9 {
                    continue;
                }
                drawn += 1;
                let grown = (a.0 - b.0) / (a.1 - b.1);
                let off = (a.0 - a.1) - (a.0 - a.1).round();
                if (grown - 1.0).abs() > 0.01 || off.abs() > 0.05 {
                    let name = match mesh.texture_id {
                        TextureId::Managed(0) => "letters",
                        _ => &meta.name,
                    };
                    let what =
                        format!("{name} {:?}: x{grown:.3}, off by {off:.2}", meta.resolution);
                    *wrong.entry(what).or_insert(0) += 1;
                }
            }
        }
    }
    (drawn, wrong)
}

#[test]
fn letters_and_icons_are_on_the_pixels() {
    super::isolated("pixels::letters_and_icons_are_on_the_pixels", || {
        let work = super::work_dir();
        let files = ["main.rs", "notes.txt"].map(|n| {
            let f = work.join(n);
            std::fs::write(&f, "fn first() {}\n\nfn second() {\n    first();\n}\n").unwrap();
            f
        });
        let mut ui = Ui::sized(false, &files, WINDOW);
        ui.app().pending_commands.push(IDM_VIEW_FUNC_LIST);
        ui.settle();
        let mut problems = Problems::default();
        for theme in ["Material Icon Theme", "None (document state icons)"] {
            let all = crate::extensions::palette_themes(ui.app());
            let found = all.iter().find(|(t, _)| t.ends_with(theme));
            let Some((_, id)) = found else {
                problems.add(format!("no icon theme {theme}"));
                continue;
            };
            let ctx = ui.h.ctx.clone();
            crate::extensions::run(ui.app(), &ctx, *id);
            for scale in SCALES {
                // (of the screen: Interface Zoom is the program's own)
                let screen = ui.h.input_mut().viewports.entry(egui::ViewportId::ROOT);
                screen.or_default().native_pixels_per_point = Some(scale);
                ui.resize(WINDOW / scale);
                ui.settle();
                let is = ctx.pixels_per_point();
                problems.check(is == scale, || format!("{scale}: the scale is {is}"));
                let (drawn, wrong) = look(&ui, scale);
                problems.check(drawn > 300, || format!("{scale}: only {drawn} drawn"));
                for (what, times) in wrong {
                    problems.add(format!("{theme}, scale {scale}: {times} times {what}"));
                }
            }
        }
        problems.finish();
    });
}
