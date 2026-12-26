//! Find in Files and Replace in Files with files of other encodings, and
//! the results that can be edited.

use super::driver::Ui;
use super::replace_files::{press, wait};
use super::{isolated, work_dir};
use crate::hits::{FileHits, Hit};
use crate::resources::cmd::{IDM_SEARCH_FINDINFILES, IDM_SEARCH_REPLACE};
use egui::{Key, Modifiers};
use nex_core::Encoding;

/// Ctrl, as egui reports it: "command" on every system but macOS.
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

/// UTF-16 files are found and changed, and keep their encoding. Binary
/// files, and UTF-16 that would not survive being saved, stay as they are.
#[test]
fn utf16_files() {
    isolated("search::utf16_files", || {
        let dir = work_dir();
        let text = |word: &str| format!("first line\r\n{word} naïve 日本 😀\r\n");
        let encodings = [
            ("utf8.txt", Encoding::Utf8),
            ("utf16le.txt", Encoding::Utf16LeBom),
            ("utf16be.txt", Encoding::Utf16BeBom),
        ];
        for (name, encoding) in encodings {
            std::fs::write(dir.join(name), nex_core::encode(&text("apple"), encoding)).unwrap();
        }
        let binary = b"\x7fELF\0\0apple\0".to_vec();
        std::fs::write(dir.join("binary.bin"), &binary).unwrap();
        // half a character at the end
        let mut broken = nex_core::encode("apple", Encoding::Utf16LeBom);
        broken.push(b'x');
        std::fs::write(dir.join("broken.txt"), &broken).unwrap();

        let mut ui = Ui::sized(false, &[], egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_SEARCH_FINDINFILES);
        ui.settle();
        let find = &mut ui.app().dialogs.find;
        find.set_text("IDFINDWHAT", "apple");
        find.set_text("IDREPLACEWITH", "pear");
        find.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
        ui.settle();
        press(&mut ui, "Find All");
        wait(&mut ui, "4 hits in 4 files of 5 searched");

        ui.app().run_command(&ctx, IDM_SEARCH_FINDINFILES);
        ui.settle();
        press(&mut ui, "Replace in Files");
        wait(&mut ui, "3 matches in 3 files");
        press(&mut ui, "Replace 3 matches in 3 files");
        wait(&mut ui, "Replaced 3 matches in 3 files");
        for (name, encoding) in encodings {
            assert_eq!(
                std::fs::read(dir.join(name)).unwrap(),
                nex_core::encode(&text("pear"), encoding),
                "{name}"
            );
        }
        assert_eq!(std::fs::read(dir.join("binary.bin")).unwrap(), binary);
        assert_eq!(std::fs::read(dir.join("broken.txt")).unwrap(), broken);
    });
}

/// "Edit search results" does not save a broken UTF-16 file without the
/// bytes it could not show.
#[test]
fn broken_utf16_in_editable_results() {
    isolated("search::broken_utf16_in_editable_results", || {
        let path = work_dir().join("broken.txt");
        let mut broken = nex_core::encode("apple", Encoding::Utf16LeBom);
        broken.push(b'x');
        std::fs::write(&path, &broken).unwrap();

        // closed, and open in a tab
        for open in [vec![], vec![path.clone()]] {
            let mut ui = Ui::sized(false, &open, egui::vec2(1400.0, 900.0));
            let hit = Hit {
                line: 0,
                cols: (0, 5),
                text: "apple".into(),
                more: Vec::new(),
            };
            let file = FileHits {
                name: "broken.txt".into(),
                path: Some(path.clone()),
                tab: None,
                hits: vec![hit].into(),
                collapsed: false,
                notes: Vec::new(),
            };
            crate::find_ops::show_results_editable(ui.app(), "Results".into(), vec![file]);
            ui.settle();
            let excerpt = ui
                .seen()
                .into_iter()
                .filter(|s| s.value.starts_with("apple"))
                // under the editor, which shows the file too when it is open
                .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
                .expect("no excerpt");
            ui.click_at(excerpt.rect.left_center() + egui::vec2(2.0, 0.0));
            ui.type_text("pine");
            ui.key(CTRL, Key::S);
            let done = ui.message().unwrap_or_default();
            assert!(done.contains("Saved 0 files; not saved"), "{done}");
            assert_eq!(std::fs::read(&path).unwrap(), broken);
        }
    });
}

/// Replace All in All Opened Documents with nothing to find: nothing goes
/// between all the characters, asked first or not.
#[test]
fn replace_nothing_in_opened_documents() {
    isolated("search::replace_nothing_in_opened_documents", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple apple").unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_SEARCH_REPLACE);
        ui.settle();
        let replace = |ui: &mut Ui, what: &str, asks: bool| {
            let find = &mut ui.app().dialogs.find;
            find.set_checked("IDC_CONFIRMREPLACEOPENDOCS", asks);
            find.set_text("IDFINDWHAT", what);
            find.set_text("IDREPLACEWITH", "pear");
            assert!(crate::find_ops::dialog_button(
                ui.app(),
                &ctx,
                "IDC_REPLACE_OPENEDFILES"
            ));
            ui.settle();
        };
        for asks in [true, false] {
            replace(&mut ui, "", asks);
            assert!(ui.seen().iter().all(|s| s.label != "Yes"), "it asked");
            assert_eq!(ui.text(), "apple apple");
        }
        replace(&mut ui, "apple", false);
        assert_eq!(ui.text(), "pear pear");
    });
}

/// A regular expression that is not valid is not "0 occurrences".
#[test]
fn replace_with_a_broken_expression() {
    isolated("search::replace_with_a_broken_expression", || {
        let path = work_dir().join("text.txt");
        std::fs::write(&path, "apple").unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_SEARCH_REPLACE);
        ui.settle();
        let find = &mut ui.app().dialogs.find;
        find.set_text("IDFINDWHAT", "(");
        find.set_text("IDREPLACEWITH", "pear");
        find.set_text("radio:IDNORMAL", "IDREGEXP");
        find.set_checked("IDC_CONFIRMREPLACEOPENDOCS", false);
        crate::find_ops::dialog_button(ui.app(), &ctx, "IDC_REPLACE_OPENEDFILES");
        ui.settle();
        let done = ui.message().unwrap_or_default();
        assert!(done.contains("Invalid Regular Expression"), "{done}");
        assert_eq!(ui.text(), "apple");
    });
}
