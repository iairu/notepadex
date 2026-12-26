//! The first field of the status bar, with a message too long for it.

use super::driver::Ui;
use super::{isolated, work_dir};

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
