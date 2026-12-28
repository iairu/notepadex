//! Edit > Auto-Completion with the language's function list: what typing
//! offers, and the hint that follows the caret through the parameters.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::*;
use egui::{Key, Modifiers};

fn open(name: &str, text: &str) -> Ui {
    let path = work_dir().join(name);
    std::fs::write(&path, text).unwrap();
    let mut ui = Ui::sized(
        false,
        std::slice::from_ref(&path),
        egui::vec2(1100.0, 600.0),
    );
    let end = ui.app().doc().len_chars();
    ui.app().doc().set_caret(end, false);
    ui.app().tab().view.focus = true;
    ui.settle();
    ui
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

fn listed(ui: &mut Ui) -> Vec<String> {
    let list = ui.app().tab().view.lsp.completion.clone();
    list.map_or(Vec::new(), |l| {
        l.entries.into_iter().map(|e| e.label).collect()
    })
}

/// The first line of the hint, and the parameter it marks.
fn hint(ui: &mut Ui) -> Option<(String, String)> {
    let tip = ui.app().tab().view.lsp.calltip.clone()?;
    let text = &tip.signatures[tip.current];
    let marked = tip.param.map_or(String::new(), |(a, b)| {
        text.chars().skip(a).take(b - a).collect()
    });
    Some((text.lines().next().unwrap().to_string(), marked))
}

fn some(text: &str, marked: &str) -> Option<(String, String)> {
    Some((text.to_string(), marked.to_string()))
}

#[test]
fn functions_of_a_language() {
    isolated("completion::functions_of_a_language", || {
        let mut ui = open("text.lua", "x = string.f");
        run(&mut ui, IDM_EDIT_AUTOCOMPLETE);
        assert_eq!(listed(&mut ui), ["find", "format"]);
        ui.type_text("o");
        assert_eq!(listed(&mut ui), ["format"]);
        ui.key(Modifiers::NONE, Key::Backspace);
        assert_eq!(listed(&mut ui), ["find", "format"]);
        // moving away closes it
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        assert!(listed(&mut ui).is_empty());
        ui.key(Modifiers::NONE, Key::ArrowRight);
        ui.type_text("o");
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(ui.text(), "x = string.format");
    });
}

/// Preferences > Auto-Completion > Enable auto-completion on each input.
#[test]
fn functions_while_typing() {
    isolated("completion::functions_while_typing", || {
        let mut ui = open("text.sql", "SELECT ");
        let page = ui.app().dialogs.preference_page("Auto-Completion");
        assert!(page.checked("IDD_AUTOC_ENABLECHECK"));
        for c in ["C", "O", "U", "N"] {
            ui.type_text(c);
        }
        assert!(listed(&mut ui).contains(&"COUNT".into()));
        ui.type_text("T");
        ui.type_text("(");
        assert!(listed(&mut ui).is_empty());
        assert_eq!(hint(&mut ui), some("NUMBER COUNT(*)", "*"));
    });
}

#[test]
fn hint_follows_the_parameters() {
    isolated("completion::hint_follows_the_parameters", || {
        let mut ui = open("text.c", "access(");
        run(&mut ui, IDM_EDIT_FUNCCALLTIP);
        let access = "int access(const char *path, int amode)";
        assert_eq!(hint(&mut ui), some(access, "const char *path"));
        ui.type_text("\"a, b\"");
        assert_eq!(hint(&mut ui), some(access, "const char *path"));
        ui.type_text(",");
        assert_eq!(hint(&mut ui), some(access, "int amode"));
        // out of the call
        ui.type_text(")");
        assert_eq!(hint(&mut ui), None);
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        assert_eq!(hint(&mut ui), None);
    });
}

/// AutoIt is served by the engine built into NotepadEX: the functions of
/// the list join what it offers.
#[test]
fn functions_beside_the_built_in_engine() {
    isolated("completion::functions_beside_the_built_in_engine", || {
        let mut ui = open("text.au3", "_ArrayAd");
        let id = ui.app().tab().id;
        let wait = |ui: &mut Ui, done: &dyn Fn(&mut Ui) -> bool| {
            for _ in 0..500 {
                if done(ui) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
                ui.frame();
            }
            panic!("nothing came");
        };
        wait(&mut ui, &|ui| crate::lsp::builtin_running(ui.app(), id));
        run(&mut ui, IDM_EDIT_AUTOCOMPLETE);
        wait(&mut ui, &|ui| listed(ui).contains(&"_ArrayAdd".into()));
        // Esc closes the engine's list for good, also one still on its way
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        assert_eq!(listed(&mut ui), Vec::<String>::new());
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_EDIT_AUTOCOMPLETE);
        ui.app().tab().view.lsp.close_completion();
        for _ in 0..50 {
            ui.frame();
            assert_eq!(listed(&mut ui), Vec::<String>::new());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        run(&mut ui, IDM_EDIT_AUTOCOMPLETE);
        wait(&mut ui, &|ui| listed(ui).contains(&"_ArrayAdd".into()));
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(ui.text(), "_ArrayAdd");
        ui.app().doc().replace_range(9, 9, "($a, ");
        ui.app().doc().set_caret(14, false);
        run(&mut ui, IDM_EDIT_FUNCCALLTIP);
        wait(&mut ui, &|ui| hint(ui).is_some());
        assert_eq!(hint(&mut ui).unwrap().1, "$vValue");
    });
}

/// The words of a long document are found in the background: the list
/// follows, and serves the rest of the word.
#[test]
fn words_of_a_long_document() {
    isolated("completion::words_of_a_long_document", || {
        let text = format!(
            "walnut walrus wand {}\n",
            "some more text\n".repeat(100_000)
        );
        let mut ui = open("text.txt", &text);
        let until = |ui: &mut Ui, words: &[&str]| {
            for _ in 0..500 {
                if listed(ui) == words {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                ui.settle();
            }
            panic!("{:?} is not {words:?}", listed(ui));
        };
        ui.type_text("w");
        until(&mut ui, &["walnut", "walrus", "wand"]);
        // no search from here on: the list is right at once
        ui.type_text("a");
        assert_eq!(listed(&mut ui), ["walnut", "walrus", "wand"]);
        ui.type_text("l");
        assert_eq!(listed(&mut ui), ["walnut", "walrus"]);
        ui.key(Modifiers::NONE, Key::Backspace);
        assert_eq!(listed(&mut ui), ["walnut", "walrus", "wand"]);
        ui.type_text("lr");
        ui.key(Modifiers::NONE, Key::Enter);
        // the next word is searched anew: the one typed is there too
        ui.type_text(" walrusses w");
        until(&mut ui, &["walnut", "walrus", "walrusses", "wand"]);
        // words that come too late, after the caret moved, open nothing
        ui.type_text(" m");
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            ui.settle();
        }
        assert!(listed(&mut ui).is_empty());
        assert!(ui.text().ends_with("\nwalrus walrusses w m"));
    });
}

/// The list is as wide as the rows it shows need: no gap between a name and
/// its signature, and nothing kept free for entries that are not on screen.
#[test]
fn list_fits_what_it_shows() {
    isolated("completion::list_fits_what_it_shows", || {
        let mut ui = open("text.vert", "void main() {\n    Emit");
        let entry = |label: &str, detail: &str| crate::lsp_ui::CompletionEntry {
            label: label.into(),
            detail: Some(detail.into()),
            kind: Some(3),
            styled: None,
            deprecated: false,
        };
        let mut width = |name: &str, entries, selected| {
            ui.app().tab().view.lsp.completion = Some(crate::lsp_ui::CompletionList {
                entries,
                selected,
                word_start: 18,
                local: true,
                doc: None,
            });
            ui.settle();
            ui.shot(name);
            let id = egui::Id::unique("lsp_completion");
            let area = ui.h.ctx.memory(|m| m.area_rect(id));
            area.expect("the list is shown").width()
        };
        let mut short: Vec<_> = ["abs", "acos", "acosh", "asin", "asinh", "atan"]
            .iter()
            .chain(&["cos", "cosh", "sin", "tan"])
            .map(|n| entry(n, &format!("genType {n}(genType x)")))
            .collect();
        let alone = width("completion-short", short.clone(), 0);
        // one far down the list does not widen it until it is reached
        let long = "x".repeat(300);
        short.push(entry(&long, &long));
        let last = short.len() - 1;
        assert_eq!(width("completion-more", short.clone(), 0), alone);
        let widest = width("completion-long", short, last);
        assert!(alone < 330.0, "{alone} wide for short names");
        assert!(alone < widest && widest < 700.0, "{widest} at most");
        let glsl = vec![
            entry(
                "EmitMeshTasksEXT",
                "void EmitMeshTasksEXT(uint groupCountX, uint groupCountY, uint groupCountZ)",
            ),
            entry("EmitStreamVertex", "void EmitStreamVertex(int stream)"),
            entry("EmitVertex", "void EmitVertex()"),
            entry("EndStreamPrimitive", "void EndStreamPrimitive(int stream)"),
            entry("abs", "genType abs(genType x)"),
            entry("acosh", "genType acosh(genType x)"),
        ];
        // (each is cut after a whole letter)
        let letter = 12.0;
        let signatures = width("completion-glsl", glsl, 0);
        assert!(
            signatures <= widest + letter,
            "{signatures} wide, {widest} at most"
        );
    });
}
