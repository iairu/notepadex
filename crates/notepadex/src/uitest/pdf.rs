//! A PDF read, reviewed and filled in with the pointer and the keyboard.

use super::driver::{Seen, Ui};
use super::{isolated, take_outside, work_dir};
use egui::accesskit::Role;
use egui::{pos2, vec2, Key, Modifiers, PointerButton, Pos2};

const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

fn all(ui: &Ui, role: Role, label: &str) -> Vec<Seen> {
    let mut seen = ui.seen();
    seen.retain(|s| s.role == role && s.label.starts_with(label));
    seen
}

fn find(ui: &Ui, role: Role, label: &str) -> Seen {
    let found = all(ui, role, label);
    let exact = found.iter().find(|s| s.label == label);
    exact
        .or(found.first())
        .cloned()
        .unwrap_or_else(|| panic!("no {role:?} {label:?}"))
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let at = find(ui, role, label).rect.center();
    ui.click_at(at);
}

/// Presses at `from`, moves in steps and lets go at `to`.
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

/// Waits for the pages to be drawn, on their threads.
fn drawn(ui: &mut Ui) {
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        ui.frame();
    }
}

fn open(ui: &mut Ui) -> hayro::hayro_syntax::Pdf {
    let bytes = ui.app().tab().doc.to_bytes();
    hayro::hayro_syntax::Pdf::new(bytes).unwrap()
}

#[test]
fn read_review_and_fill_in() {
    isolated("pdf::read_review_and_fill_in", || {
        let path = work_dir().join("report.pdf");
        let original = crate::pdf_view::tests::report();
        std::fs::write(&path, &original).unwrap();
        // it would add a line end and take blanks off
        std::fs::write(
            work_dir().join(".editorconfig"),
            "root = true\n[*]\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n",
        )
        .unwrap();
        let size = vec2(1300.0, 860.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&path), size);
        drawn(&mut ui);
        ui.shot("pdf-contents");

        // the contents are open, as the file asks for; one leads to a page
        press(&mut ui, Role::Button, "Details");
        assert_eq!(find(&ui, Role::TextInput, "").value, "3");
        press(&mut ui, Role::Button, "⏴");
        assert_eq!(find(&ui, Role::TextInput, "").value, "1");
        // a link to another page, and one to the web
        press(&mut ui, Role::Link, "Page 3");
        assert_eq!(find(&ui, Role::TextInput, "").value, "3");
        press(&mut ui, Role::Button, "⏴");
        take_outside();
        press(&mut ui, Role::Link, "https://example.com/more");
        let asked = take_outside();
        assert!(
            asked.iter().any(|a| a.contains("https://example.com/more")),
            "{asked:?}"
        );

        // text dragged over, then Highlight. The line above the link:
        let link = find(&ui, Role::Link, "Page 3").rect;
        let up = link.height() * 0.9;
        let from = pos2(link.left() + 2.0, link.center().y - up);
        drag(&mut ui, from, from + vec2(link.width() * 0.6, 0.0));
        press(&mut ui, Role::Button, "Highlight");
        assert!(ui.app().tab().doc.is_dirty());
        assert!(ui.text().contains("/Highlight"));
        // a click opens it; it gets a comment
        press(&mut ui, Role::Button, "Highlight: ");
        ui.type_text("Which regions?");
        drawn(&mut ui);
        ui.shot("pdf-comment");
        // (the toolbar has a Save too)
        let save = all(&ui, Role::Button, "Save");
        let save = save.iter().find(|s| s.dialog.is_some()).unwrap();
        ui.click_at(save.rect.center());
        assert!(ui.text().contains("(Which regions?)"));
        press(&mut ui, Role::Button, "Comments");
        drawn(&mut ui);
        ui.shot("pdf-comments");
        find(&ui, Role::Button, "Highlight, page 1: Which regions?");

        // a comment on a place
        press(&mut ui, Role::Button, "Comment");
        ui.click_at(pos2(link.right() + 200.0, link.top()));
        ui.type_text("Add a chart here");
        ui.key(Modifiers::COMMAND, Key::Enter);
        find(&ui, Role::Button, "Comment, page 1: Add a chart here");

        // Undo and Redo, a change at a time
        ui.key(Modifiers::COMMAND, Key::Z);
        assert!(all(&ui, Role::Button, "Comment, page 1").is_empty());
        ui.key(Modifiers::COMMAND, Key::Y);
        find(&ui, Role::Button, "Comment, page 1: Add a chart here");

        // a command for text does not reach the file's bytes
        let before = ui.text();
        ui.app()
            .pending_commands
            .push(crate::resources::cmd::IDM_EDIT_DUP_LINE);
        ui.settle();
        assert_eq!(ui.text(), before);

        // the form on the next page
        ui.app()
            .pending_commands
            .push(crate::pdf_view::CMD_PDF_NEXT_PAGE);
        ui.settle();
        drawn(&mut ui);
        press(&mut ui, Role::TextInput, "Your name");
        ui.type_text("Ľudmila Čierna");
        // Tab: on to the check box, which Space ticks
        ui.key(Modifiers::NONE, Key::Tab);
        ui.key(Modifiers::NONE, Key::Space);
        assert_eq!(find(&ui, Role::CheckBox, "wrap").toggled, Some(true));
        let large = all(&ui, Role::RadioButton, "size")[1].rect.center();
        ui.click_at(large);
        assert_eq!(all(&ui, Role::RadioButton, "size")[1].toggled, Some(true));
        press(&mut ui, Role::ComboBox, "country");
        press(&mut ui, Role::Button, "Czechia");
        press(&mut ui, Role::TextInput, "notes");
        ui.type_text("Please ring twice, the bell is broken and nobody hears it.");
        ui.click_at(large + vec2(200.0, 0.0));
        assert!(ui.text().contains("nobody hears it.)"));
        assert_eq!(
            find(&ui, Role::TextInput, "Your name").value,
            "Ľudmila Čierna"
        );
        drawn(&mut ui);
        ui.shot("pdf-form");

        // Ctrl+S takes what is being typed along
        press(&mut ui, Role::TextInput, "notes");
        ui.type_text("Leave it at the door");
        // saved: the old file, and what was added after it
        ui.key(CTRL, Key::S);
        assert!(!ui.app().tab().doc.is_dirty());
        let saved = std::fs::read(&path).unwrap();
        assert!(saved.starts_with(&original));
        assert_eq!(saved, ui.app().tab().doc.to_bytes());
        assert!(ui.text().contains("/V (Leave it at the door)"));
        assert_eq!(open(&mut ui).pages().len(), 3);
        if let Some(dir) = std::env::var_os("NOTEPADEX_SHOTS") {
            std::fs::write(std::path::Path::new(&dir).join("saved.pdf"), &saved).unwrap();
        }

        // read-only: nothing changes
        ui.app().tab().view.read_only = true;
        let wrap = find(&ui, Role::CheckBox, "wrap").rect.center();
        ui.click_at(wrap);
        assert!(!ui.app().tab().doc.is_dirty());
    });
}

#[test]
fn page_thumbnails() {
    isolated("pdf::page_thumbnails", || {
        use crate::pdf_view::tests::{book, small_pictures};
        let path = work_dir().join("book.pdf");
        std::fs::write(&path, book(200)).unwrap();
        let size = vec2(1100.0, 860.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&path), size);
        drawn(&mut ui);
        // the panel is closed: nothing is drawn for it
        assert_eq!(small_pictures(ui.app()), 0);
        press(&mut ui, Role::Button, "Contents");
        press(&mut ui, Role::Button, "Thumbnails");
        drawn(&mut ui);
        ui.shot("pdf-thumbnails");
        let some = small_pictures(ui.app());
        assert!((4..=30).contains(&some), "{some}");
        assert_eq!(find(&ui, Role::Button, "Page 1").toggled, Some(true));

        // a click goes there
        press(&mut ui, Role::Button, "Page 3");
        assert_eq!(find(&ui, Role::TextInput, "").value, "3");
        assert_eq!(find(&ui, Role::Button, "Page 3").toggled, Some(true));

        // the list goes along with the pages, and lets go of what it left
        ui.app()
            .pending_commands
            .push(crate::pdf_view::CMD_PDF_LAST_PAGE);
        ui.settle();
        drawn(&mut ui);
        ui.shot("pdf-thumbnails-end");
        assert_eq!(find(&ui, Role::Button, "Page 200").toggled, Some(true));
        assert!(all(&ui, Role::Button, "Page 3").is_empty());
        assert!(small_pictures(ui.app()) <= 30);

        // scrolled on its own it stays where it is
        let list = find(&ui, Role::Button, "Page 200").rect.center();
        ui.hover(list);
        ui.wheel(4000.0);
        drawn(&mut ui);
        assert!(all(&ui, Role::Button, "Page 200").is_empty());
        assert_eq!(find(&ui, Role::TextInput, "").value, "200");

        // which list it was is a setting
        assert_eq!(crate::pdf_view::side_setting(ui.app()), "thumbnails");
        // the command closes it, and opens it again
        for open in [false, true] {
            ui.app()
                .pending_commands
                .push(crate::pdf_view::CMD_PDF_THUMBNAILS);
            ui.settle();
            assert_eq!(all(&ui, Role::Button, "Thumbnails").len(), open as usize);
        }
    });
}
