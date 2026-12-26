//! What Notepad++ plugins paint straight onto the text: where they are told
//! that the text is, and what is seen of their painting.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::npp::ink::{self, Sent};
use crate::npp::msgs::*;
use crate::npp::wire::{Reader, Writer};
use crate::resources::cmd::{IDM_EDIT_RTL, IDM_VIEW_WRAP};
use egui::{pos2, vec2};

const PLUGIN: u32 = 7;

fn open(text: &str) -> Ui {
    let file = work_dir().join("text.txt");
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::sized(false, &[file], vec2(1000.0, 700.0));
    ui.settle();
    ui
}

fn send(ui: &mut Ui, msg: u32, w: usize, l: isize) -> isize {
    // SAFETY: messages with numbers only.
    unsafe { crate::npp::sci_message(ui.app(), 0, msg, w, l) }
}

/// Puts the caret at char `pos` and checks that plugins are told the place
/// it is drawn at, and find the position there.
fn check(ui: &mut Ui, pos: usize) {
    let doc = ui.app().doc();
    doc.set_caret(pos, false);
    let byte = doc.slice(0, pos).len() as isize;
    ui.app().tab().view.reveal_caret = true;
    ui.settle();
    let view = &ui.app().tab().view;
    let (mut caret, corner) = (view.caret_rect.unwrap(), view.screen_rect.unwrap().min);
    if view.rtl {
        // (kept as it is before all is mirrored)
        let clip = view.text_rect.unwrap();
        caret.min.x = clip.left() + clip.right() - caret.min.x;
    }
    let x = send(ui, SCI_POINTXFROMPOSITION, 0, byte);
    let y = send(ui, SCI_POINTYFROMPOSITION, 0, byte);
    let off = (caret.min - corner) - vec2(x as f32, y as f32);
    assert!(off.length() < 3.0, "{pos}: {x}, {y}, drawn at {caret:?}");
    let at = send(ui, SCI_POSITIONFROMPOINT, x as usize, y + 3);
    assert_eq!(at, byte, "back again");
    let at = send(ui, SCI_POSITIONFROMPOINTCLOSE, x as usize, y + 3);
    assert_eq!(at, byte);
}

#[test]
fn plugins_know_where_the_text_is() {
    isolated("plugin_ink::plugins_know_where_the_text_is", || {
        let long = "word ".repeat(80);
        let lines: String = (0..200).map(|i| format!("\tline {i} é日x\n")).collect();
        let mut ui = open(&format!("{long}\n{lines}"));
        let last = ui.app().doc().len_chars();
        check(&mut ui, 5);
        check(&mut ui, 409);
        // scrolled down, and sideways
        check(&mut ui, last - 3);
        check(&mut ui, 395);
        ui.app().pending_commands.push(IDM_VIEW_WRAP);
        ui.settle();
        check(&mut ui, 395);
        check(&mut ui, 412);
        ui.app().pending_commands.push(IDM_VIEW_WRAP);
        ui.app().pending_commands.push(IDM_EDIT_RTL);
        ui.settle();
        check(&mut ui, 409);

        // in the margin there is no text
        assert_eq!(send(&mut ui, SCI_POSITIONFROMPOINTCLOSE, 1_000_000, 5), -1);
        let height = send(&mut ui, SCI_TEXTHEIGHT, 0, 0);
        assert!((10..40).contains(&height), "{height}");
        assert!(
            send(&mut ui, SCI_GETMARGINWIDTHN, 0, 0) > 10,
            "line numbers"
        );
        send(&mut ui, SCI_SETMARGINWIDTHN, 4, 33);
        assert_eq!(send(&mut ui, SCI_GETMARGINWIDTHN, 4, 0), 33);
    });
}

#[test]
fn what_a_plugin_paints_is_seen_on_the_text() {
    isolated(
        "plugin_ink::what_a_plugin_paints_is_seen_on_the_text",
        || {
            let mut ui = open(&"some text\n".repeat(100));
            let area = ui.app().tab().view.screen_rect.unwrap();
            let place = [area.min.x, area.min.y, area.width(), area.height()].map(|n| n as i32);
            let ctx = ui.app().npp.ctx.clone().unwrap();
            ink::look(ui.app(), [Some(place), None]);
            assert!(ui.app().npp.ink.due(PLUGIN).is_some());
            let canvas = ui.app().npp.ink.views(PLUGIN)[0].unwrap();
            let size = [canvas.place[2] as usize, canvas.place[3] as usize];
            let key = ink::pixel(ink::key(canvas.back));
            // a red bar over two tiles, from (300, 200) on
            let mut p = vec![key; size[0] * size[1]];
            for y in 200..210 {
                p[y * size[0] + 300..][..150].fill(0xFF_0000);
            }
            let (w, _) = Sent::default().write(Writer::default(), size, Some((&p, key)));
            let (w, _) = Sent::default().write(w, [0; 2], None);
            let before = ui.picture();
            let taken = ui.app().npp.ink.take(&ctx, PLUGIN, &mut Reader(&w.0));
            assert_eq!(taken, Some(()));
            ui.frame();

            let red = |ui: &Ui, y: f32| {
                let now = ui.picture();
                let at = pos2(area.min.x + 350.0, area.min.y + y);
                now.px[at.y as usize * now.size[0] + at.x as usize] == [255, 0, 0, 255]
            };
            assert!(red(&ui, 205.0) && !red(&ui, 195.0) && !red(&ui, 215.0));
            let now = ui.picture();
            let changed = now.px.iter().zip(&before.px).filter(|(a, b)| a != b);
            let n = changed.count();
            assert!((1400..1700).contains(&n), "only the bar: {n}");

            // until the plugin painted again it goes with the text
            ui.app().tab().view.scroll_to_line = Some(3);
            ui.settle();
            let row = ui.app().tab().view.text_area.unwrap().cell.y;
            assert!(red(&ui, 205.0 - 3.0 * row) && !red(&ui, 205.0));
            // and is not on another document
            ui.app().new_document();
            ui.settle();
            assert!(!red(&ui, 205.0 - 3.0 * row));
        },
    );
}
