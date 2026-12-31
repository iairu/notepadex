//! What is drawn on the line of the caret, as a screen reader says it
//! (crate::line_notes).

use super::driver::Ui;
use crate::line_notes::{CHANGES, SOUNDS};
use crate::lsp_ui::Squiggle;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::NodeT;
use std::time::{Duration, Instant};

const TEXT: &str =
    "let a = 1;\nlet b = ;\n// a sentense here\nlet c = 3;\nlet d = 4;\nlet e = 5;\n";

fn open(name: &str) -> Ui {
    // no language server, which would have a say
    let config = crate::lsp::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let off = r#"{ "enabled": false, "auto_install": false }"#;
    std::fs::write(config.join("lsp.json"), off).unwrap();
    let file = super::work_dir().join(name);
    std::fs::write(&file, TEXT).unwrap();
    let mut ui = Ui::paced(false, &[file], vec2(1000.0, 700.0), 0.1);
    let app = ui.app();
    let lang = crate::lsp::language_of(app, 0);
    app.syntax.wait(lang, &app.tabs[0].doc);
    // the dictionary is read on a thread
    let began = Instant::now();
    while ui.app().tabs[0].view.spell.misses.is_empty() {
        assert!(began.elapsed() < Duration::from_secs(60), "no dictionary");
        std::thread::sleep(Duration::from_millis(10));
        ui.frame();
    }
    rest(&mut ui);
    ui
}

fn rest(ui: &mut Ui) {
    for _ in 0..12 {
        ui.frame();
    }
}

/// What a screen reader is told to say.
fn said(ui: &Ui) -> String {
    let status = |n: &egui_kittest::Node<'_>| n.accesskit_node().role() == Role::Status;
    let live = ui.h.root().children_recursive().filter(status);
    let live = live.map(|n| n.accesskit_node().label().unwrap_or_default());
    let live = live.collect::<Vec<_>>().join(" ");
    live.trim_matches([' ', '\u{200B}']).to_string()
}

/// What is said once the caret came to `line`.
fn go(ui: &mut Ui, line: usize) -> String {
    crate::a11y::announce(&ui.h.ctx, "-");
    let doc = &mut ui.app().tabs[0].doc;
    doc.set_caret(doc.line_start(line), false);
    rest(ui);
    said(ui)
}

fn error(ui: &mut Ui, line: usize, message: &str) -> Squiggle {
    let doc = &ui.app().tabs[0].doc;
    Squiggle {
        start: doc.line_start(line),
        end: doc.line_start(line) + 3,
        severity: 1,
        message: message.into(),
        unnecessary: false,
        deprecated: false,
    }
}

#[test]
fn said_as_the_caret_comes_to_a_line() {
    super::isolated("line_notes::said_as_the_caret_comes_to_a_line", || {
        let mut ui = open("a.js");
        let there = go(&mut ui, 1);
        assert!(there.starts_with("Syntax error"), "{there}");
        assert_eq!(go(&mut ui, 0), "-");
        assert_eq!(go(&mut ui, 2), "Misspelt: sentense");

        // passed by with an arrow key held down: only where it rests
        crate::a11y::announce(&ui.h.ctx, "-");
        for line in 0..4 {
            let doc = &mut ui.app().tabs[0].doc;
            doc.set_caret(doc.line_start(line), false);
            ui.frame();
            assert_eq!(said(&ui), "-");
        }
        rest(&mut ui);
        assert_eq!(said(&ui), "-");

        // the margin
        let path = ui.app().tabs[0].doc.path.clone().unwrap();
        crate::debugger::toggle_at(ui.app(), &path, 4);
        ui.app().tabs[0].doc.toggle_bookmark(4);
        assert_eq!(go(&mut ui, 4), "Breakpoint. Bookmark");

        // an error that comes to the line where the caret is, once
        let late = error(&mut ui, 4, "no such\n name.");
        ui.app().tabs[0].view.lsp.squiggles = vec![late];
        rest(&mut ui);
        assert_eq!(said(&ui), "Error: no such name");
        crate::a11y::announce(&ui.h.ctx, "-");
        rest(&mut ui);
        assert_eq!(said(&ui), "-");

        // sounds are played only when they are wanted
        super::take_outside();
        go(&mut ui, 1);
        assert_eq!(super::take_outside(), Vec::<String>::new());
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked(SOUNDS, true);
        go(&mut ui, 0);
        go(&mut ui, 1);
        let heard = super::take_outside();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert!(heard[0].starts_with("tones"), "{heard:?}");
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked("IDC_CHECK_MUTE_SOUNDS", true);
        go(&mut ui, 0);
        go(&mut ui, 1);
        assert_eq!(super::take_outside(), Vec::<String>::new());
    });
}

#[test]
fn a_change_is_said_where_it_begins() {
    super::isolated("line_notes::a_change_is_said_where_it_begins", || {
        let mut ui = open("a.js");
        go(&mut ui, 3);
        crate::a11y::announce(&ui.h.ctx, "-");
        ui.type_text("let x = 1;\nlet y = 2;\nlet z = 3; ");
        for _ in 0..30 {
            ui.frame();
        }
        assert_eq!(said(&ui), "-", "what is typed is no news");
        assert_eq!(go(&mut ui, 0), "-");
        assert_eq!(go(&mut ui, 3), "Changed line");
        assert_eq!(go(&mut ui, 4), "-");
        assert_eq!(go(&mut ui, 5), "-");
        assert_eq!(go(&mut ui, 6), "-");
        assert_eq!(go(&mut ui, 5), "Changed line");
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.set_checked(CHANGES, false);
        go(&mut ui, 0);
        assert_eq!(go(&mut ui, 3), "-");
    });
}

#[test]
fn attached_to_the_text() {
    super::isolated("line_notes::attached_to_the_text", || {
        let ui = open("a.js");
        fn runs(n: egui_kittest::Node<'_>, out: &mut Vec<(String, String)>) {
            let a = n.accesskit_node();
            if a.role() == Role::MultilineTextInput {
                fn below(n: &accesskit_consumer::NodeRef<'_>, out: &mut Vec<(String, String)>) {
                    let data = n.data();
                    if let (Role::TextRun, Some(d)) = (n.role(), data.description()) {
                        out.push((data.value().unwrap_or("").into(), d.into()));
                    }
                    n.children().for_each(|c| below(&c, out));
                }
                below(&a, out);
            }
            n.children().for_each(|c| runs(c, out));
        }
        let mut found = Vec::new();
        runs(ui.h.root(), &mut found);
        assert!(
            found.contains(&("sentense".into(), "Misspelt".into())),
            "{found:?}"
        );
        assert!(
            found.iter().any(|f| f.1.starts_with("Syntax error")),
            "{found:?}"
        );
    });
}

#[test]
fn chosen_in_the_preferences() {
    super::isolated("line_notes::chosen_in_the_preferences", || {
        let mut ui = open("a.js");
        ui.app()
            .dialogs
            .set_preferences("open=MISC.;search=also without a screen reader");
        ui.settle();
        // (it is further down on the page)
        ui.hover(egui::pos2(600.0, 400.0));
        ui.wheel(-250.0);
        ui.settle();
        ui.shot("line-under-the-caret");
        let name = "Play a sound for them, also without a screen reader";
        let all = ui.seen();
        let check = all
            .iter()
            .find(|s| s.role == Role::CheckBox && s.label == name);
        let at = check.expect("the check box").rect.left_center() + vec2(6.0, 0.0);
        ui.click_at(at);
        ui.settle();
        assert!(ui.app().dialogs.preference_page("MISC.").checked(SOUNDS));
    });
}
