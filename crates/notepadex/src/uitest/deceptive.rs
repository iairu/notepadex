//! Preferences > Highlighting > Deceptive Characters (crate::deceptive).

use super::driver::Ui;
use egui::{vec2, Modifiers};
use nex_core::deceptive::Kind;
use std::time::{Duration, Instant};

const TROJAN: &str = "\
# Zľava pre šťastných zákazníkov
def is\u{200B}Admin(user):
    '''Check the role. \u{202E}\u{2066}'''; return\u{2069}\u{2066}
    return user.role == \"\u{0430}dmin\"
";

fn open(name: &str, text: impl AsRef<[u8]>) -> Ui {
    let config = crate::lsp::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let off = r#"{ "enabled": false, "auto_install": false }"#;
    std::fs::write(config.join("lsp.json"), off).unwrap();
    let file = super::work_dir().join(name);
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::paced(false, &[file], vec2(1000.0, 700.0), 0.1);
    rest(&mut ui);
    ui
}

fn rest(ui: &mut Ui) {
    for _ in 0..12 {
        ui.frame();
    }
}

fn marks(ui: &mut Ui) -> Vec<(Kind, String)> {
    let tab = &ui.app().tabs[0];
    let all = tab.view.deceptive.marks.iter();
    all.map(|m| (m.kind, tab.doc.slice(m.start, m.end)))
        .collect()
}

fn has(ui: &Ui, label: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(label) || s.value.contains(label))
}

fn click(ui: &mut Ui, label: &str) {
    let seen = ui.seen();
    let it = seen.iter().find(|s| s.label == label);
    let at = it.unwrap_or_else(|| panic!("no {label}")).rect.center();
    ui.click_at(at);
    ui.frame();
}

#[test]
fn marked_shown_and_put_right() {
    super::isolated("deceptive::marked_shown_and_put_right", || {
        let mut ui = open("shop.py", TROJAN);
        let kinds: Vec<Kind> = marks(&mut ui).into_iter().map(|m| m.0).collect();
        use Kind::*;
        assert_eq!(kinds, [Invisible, Order, Order, Order, Order, LookAlike]);
        assert!(has(&ui, "Deceptive characters: 4 that change the order"));
        ui.shot("deceptive");

        click(&mut ui, "Show Next");
        assert_eq!(ui.app().tabs[0].doc.selected_text(), "\u{200B}");
        click(&mut ui, "Show Next");
        assert_eq!(ui.app().tabs[0].doc.selected_text(), "\u{202E}");

        // typing before them moves them along
        let before = marks(&mut ui);
        ui.app().tabs[0].doc.set_caret(0, false);
        ui.frame();
        ui.type_text("# x");
        assert_eq!(marks(&mut ui), before);

        click(&mut ui, "Fix All");
        rest(&mut ui);
        assert_eq!(marks(&mut ui), []);
        assert!(!has(&ui, "Deceptive characters"));
        let text = ui.text();
        assert!(text.contains("def isAdmin(user)") && text.contains("== \"admin\""));
        assert!(text.contains("Zľava pre šťastných zákazníkov"));
        ui.key(Modifiers::COMMAND, egui::Key::Z);
        rest(&mut ui);
        assert_eq!(marks(&mut ui), before);

        // sent away, the bar comes back for new ones only
        click(&mut ui, "Not Now");
        assert!(!has(&ui, "Deceptive characters"));
        let end = ui.app().tabs[0].doc.len_chars();
        ui.app().tabs[0].doc.set_caret(end, false);
        ui.type_text("b\u{200B}c");
        rest(&mut ui);
        assert!(has(&ui, "Deceptive characters"));
    });
}

/// The tooltip and the context menu.
#[test]
fn explained() {
    super::isolated("deceptive::explained", || {
        let mut ui = open("a.js", "\u{0430}\u{0435}\u{0440}Code = 1;\n");
        assert_eq!(marks(&mut ui).len(), 1);
        let text = ui.app().tabs[0].view.text_rect.unwrap();
        let at = text.min + vec2(78.0, 10.0);
        ui.hover(at);
        rest(&mut ui);
        assert!(has(
            &ui,
            "is the Cyrillic letter U+0430, not the Latin \"a\""
        ));
        ui.shot("deceptive-tooltip");
        ui.press_at(at, egui::PointerButton::Secondary);
        ui.settle();
        ui.shot("deceptive-menu");
        click(&mut ui, "Replace with \"aep\"");
        rest(&mut ui);
        assert_eq!(ui.text(), "aepCode = 1;\n");
        assert_eq!(marks(&mut ui), []);
    });
}

#[test]
fn ordinary_and_turned_off() {
    super::isolated("deceptive::ordinary_and_turned_off", || {
        let text = "// Сахар и соль\nlet a = 'Kŕdeľ šťastných ďatľov 👩\u{200D}💻';\n";
        let mut ui = open("a.js", text);
        assert_eq!(marks(&mut ui), []);
        assert!(!has(&ui, "Deceptive characters"));

        let mut ui = open("b.js", "let a\u{200B} = 1;\n");
        assert_eq!(marks(&mut ui).len(), 1);
        let page = ui.app().dialogs.preference_page_mut("Highlighting");
        page.set_checked(crate::deceptive::SETTING, false);
        rest(&mut ui);
        assert_eq!(marks(&mut ui), []);
        assert!(!has(&ui, "Deceptive characters"));
        ui.app()
            .dialogs
            .set_preferences("open=Highlighting;search=deceptive");
        ui.settle();
        assert!(has(&ui, "Mark hidden and look-alike characters"));
        ui.shot("deceptive-setting");
    });
}

/// A long document is looked through in the background, and typing in it
/// does not wait.
#[test]
fn in_a_long_document() {
    super::isolated("deceptive::in_a_long_document", || {
        let mut text = "let žltý = 'готово'; // Привет\n".repeat(1_500);
        text.push_str("let b\u{200B} = 1;\n");
        let mut ui = open("long.js", &text);
        let until = |ui: &mut Ui, n: usize| {
            let began = Instant::now();
            while marks(ui).len() != n {
                assert!(began.elapsed() < Duration::from_secs(60));
                std::thread::sleep(Duration::from_millis(5));
                ui.frame();
            }
        };
        until(&mut ui, 1);
        ui.type_text("x\u{200B}y = 2;");
        until(&mut ui, 2);
    });
}

/// Pictures, programs and the like have such characters by chance.
#[test]
fn not_in_files_that_are_no_text() {
    super::isolated("deceptive::not_in_files_that_are_no_text", || {
        let hidden = "is\u{200B}Admin \u{202E}\n";
        let program = format!("MZ\u{3}\0\0\0{hidden}").repeat(20);
        let pdf = format!("%PDF-1.7\n{hidden}");
        let files = [
            ("setup", &program),
            ("paper", &pdf),
            ("font.ttf", &hidden.to_string()),
        ];
        for (name, text) in files {
            let mut ui = open(name, text);
            assert_eq!(ui.app().tabs[0].doc.text(), *text, "{name}");
            assert_eq!(marks(&mut ui), [], "{name}");
            assert!(!has(&ui, "Deceptive characters"), "{name}");
        }
        // a stray zero byte makes no program of source code, nor does what
        // a PDF begins with
        for (name, text) in [("a.js", format!("\0{hidden}")), ("b.py", pdf)] {
            assert_eq!(marks(&mut open(name, text)).len(), 2, "{name}");
        }
        let svg = "<svg><!-- a\u{200B}b --></svg>\n";
        // (a picture until its text is asked for)
        let mut ui = open("c.svg", svg);
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::image_view::CMD_IMAGE_AS_TEXT);
        rest(&mut ui);
        assert_eq!(marks(&mut ui).len(), 1);
    });
}
