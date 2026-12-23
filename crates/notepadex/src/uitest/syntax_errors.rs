//! Preferences > Highlighting > Incorrect Syntax (crate::syntax_errors).

use super::driver::Ui;
use crate::lsp_ui::Squiggle;
use crate::syntax_errors::SETTING;
use egui::{vec2, Modifiers};
use std::time::{Duration, Instant};

const STEP: f32 = 0.1;

fn open(name: &str, text: &str) -> Ui {
    // no language server, which would have a say
    let config = crate::lsp::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("lsp.json"),
        r#"{ "enabled": false, "auto_install": false }"#,
    )
    .unwrap();
    let file = super::work_dir().join(name);
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::paced(false, &[file], vec2(1000.0, 700.0), STEP);
    let app = ui.app();
    let lang = crate::lsp::language_of(app, 0);
    app.syntax.wait(lang, &app.tabs[0].doc);
    until_looked_through(&mut ui);
    ui
}

/// Draws until there are `n` mistakes, of a long document.
fn until_found(ui: &mut Ui, n: usize) {
    let began = Instant::now();
    while marks(ui).len() != n {
        assert!(began.elapsed() < Duration::from_secs(60), "{:?}", marks(ui));
        std::thread::sleep(Duration::from_millis(5));
        ui.frame();
    }
}

/// Lets the text rest.
fn until_looked_through(ui: &mut Ui) {
    for _ in 0..12 {
        ui.frame();
    }
}

/// The text of each mistake, and what its tooltip says.
fn marks(ui: &mut Ui) -> Vec<(String, String)> {
    let tab = &ui.app().tabs[0];
    let all = tab.view.lsp.syntax.shown();
    all.map(|s| (tab.doc.slice(s.start, s.end), s.message.clone()))
        .collect()
}

fn go(ui: &mut Ui, pos: usize) {
    ui.app().tabs[0].doc.set_caret(pos, false);
    ui.frame();
}

/// How many pixels of the text have the colour of the underlines.
fn red(ui: &mut Ui) -> usize {
    let r = ui.app().tabs[0].view.text_rect.unwrap();
    let p = ui.picture();
    let red = crate::lsp_ui::severity_color(1).to_array();
    let rows = r.top() as usize..(r.top() + 200.0) as usize;
    rows.flat_map(|y| (r.left() as usize..r.left() as usize + 400).map(move |x| (x, y)))
        .filter(|(x, y)| {
            let c = p.px[y * p.size[0] + x];
            c.iter().zip(red).all(|(a, b)| a.abs_diff(b) < 40)
        })
        .count()
}

#[test]
fn while_typing() {
    super::isolated("syntax_errors::while_typing", || {
        let text = "// é\nlet a = 1;\nlet b = ;\nlet c = 3;\n";
        let mut ui = open("a.js", text);
        let found = marks(&mut ui);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1.starts_with("Syntax error"), "{found:?}");
        assert!(red(&mut ui) > 5);
        ui.shot("syntax-error");

        // typing before it moves it along
        go(&mut ui, 5);
        ui.type_text("let z = 0; ");
        assert_eq!(marks(&mut ui), found);

        // put right, it goes at once
        let at = ui.text().find("= ;").unwrap() - 1 + 2;
        go(&mut ui, at);
        ui.type_text("2");
        assert_eq!(marks(&mut ui), []);
        until_looked_through(&mut ui);
        assert_eq!(marks(&mut ui), []);
        assert_eq!(red(&mut ui), 0);

        // what is half typed is no mistake until the text rests
        let end = ui.app().tabs[0].doc.len_chars();
        go(&mut ui, end);
        for c in ["i", "f", " ", "("] {
            ui.type_text(c);
            assert_eq!(marks(&mut ui), []);
        }
        until_looked_through(&mut ui);
        assert!(!marks(&mut ui).is_empty());
        ui.key(Modifiers::COMMAND, egui::Key::A);
        ui.key(Modifiers::NONE, egui::Key::Delete);
        until_looked_through(&mut ui);
        assert_eq!(marks(&mut ui), []);
    });
}

/// A long document, looked through in the background.
#[test]
fn in_a_long_document() {
    super::isolated("syntax_errors::in_a_long_document", || {
        let mut text = "def f(a):\n    return a\n\n".repeat(20_000);
        text.push_str("x = = 1\n");
        let mut ui = open("long.py", &text);
        until_found(&mut ui, 1);
        let end = ui.app().tabs[0].doc.len_chars();
        go(&mut ui, end);
        ui.type_text("y = = 2");
        until_found(&mut ui, 2);
    });
}

#[test]
fn a_server_goes_first() {
    super::isolated("syntax_errors::a_server_goes_first", || {
        let mut ui = open("a.js", "let a = ;\nlet b = 1;\nlet c = ;\n");
        assert_eq!(marks(&mut ui).len(), 2);
        let error = Squiggle {
            start: 0,
            end: 3,
            severity: 1,
            message: "Expression expected".into(),
            unnecessary: false,
            deprecated: false,
        };
        ui.app().tabs[0].view.lsp.squiggles = vec![error.clone()];
        ui.frame();
        assert_eq!(marks(&mut ui).len(), 1);
        // a warning says nothing about the syntax
        let warning = Squiggle {
            severity: 2,
            ..error
        };
        ui.app().tabs[0].view.lsp.squiggles = vec![warning];
        ui.frame();
        assert_eq!(marks(&mut ui).len(), 2);
    });
}

#[test]
fn turned_off() {
    super::isolated("syntax_errors::turned_off", || {
        let mut ui = open("a.js", "let a = ;\n");
        assert_eq!(marks(&mut ui).len(), 1);
        ui.app()
            .dialogs
            .set_preferences("open=Highlighting;search=incorrect syntax");
        ui.settle();
        let check = |ui: &Ui| {
            let mut all = ui.seen().into_iter();
            all.find(|s| {
                s.role == egui::accesskit::Role::CheckBox && s.label.contains("incorrect syntax")
            })
            .expect("the check box")
        };
        ui.shot("syntax-error-setting");
        let at = check(&ui).rect.left_center() + vec2(6.0, 0.0);
        ui.click_at(at);
        ui.settle();
        let page = |ui: &mut Ui| {
            let page = ui.app().dialogs.preference_page("Highlighting");
            page.checked(SETTING)
        };
        assert!(!page(&mut ui));
        assert_eq!(marks(&mut ui), []);
        ui.click_at(at);
        ui.settle();
        assert!(page(&mut ui));
        assert_eq!(marks(&mut ui).len(), 1);
    });
}

/// `"syntax_errors"` in settings.json, for one language.
#[test]
fn off_for_a_language() {
    super::isolated("syntax_errors::off_for_a_language", || {
        let settings = r#"{ "languages": { "JavaScript": { "syntax_errors": false } } }"#;
        let dir = super::work_dir().join(".zed");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), settings).unwrap();
        let mut ui = open("a.js", "let a = ;\n");
        assert_eq!(marks(&mut ui), []);
        let mut ui = open("a.py", "a = = 1\n");
        assert_eq!(marks(&mut ui).len(), 1);
    });
}
