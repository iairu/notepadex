//! Settings > Snippets: made in the window, inserted with a short word and
//! Tab, filled in with Tab, beside everything else Tab does.

use super::driver::{Seen, Ui};
use super::{isolated, work_dir};
use egui::{vec2, Key, Modifiers};

const NONE: Modifiers = Modifiers::NONE;

fn open(name: &str, text: &str) -> Ui {
    let path = work_dir().join(name);
    std::fs::write(&path, text).unwrap();
    let mut ui = Ui::sized(true, std::slice::from_ref(&path), vec2(1100.0, 720.0));
    let end = ui.app().doc().len_chars();
    ui.app().doc().set_caret(end, false);
    ui.app().tab().view.focus = true;
    ui.settle();
    ui
}

fn window(ui: &mut Ui) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, crate::snippets::CMD_WINDOW);
    ui.settle();
}

fn click(ui: &mut Ui, label: &str) {
    let all = ui.seen();
    let fits = |s: &&Seen| s.dialog.is_some() && s.label == label;
    // the field, not the label in front of it
    let found = all.iter().rfind(fits);
    let at = found.unwrap_or_else(|| panic!("no {label}")).rect.center();
    ui.click_at(at);
}

fn typed(ui: &mut Ui, text: &str) {
    for c in text.chars() {
        ui.type_text(&c.to_string());
    }
}

/// The text with the selections in brackets, and with LF: new documents have
/// the line breaks of the system.
fn shown(ui: &mut Ui) -> String {
    let doc = ui.app().doc();
    let mut t: Vec<char> = doc.text().chars().collect();
    for s in doc.selections_in_order().into_iter().rev() {
        t.insert(s.end(), ']');
        t.insert(s.start(), '[');
    }
    String::from_iter(t).replace("\r\n", "\n")
}

fn session(ui: &mut Ui) -> bool {
    ui.app().tab().view.snippets.session.is_some()
}

#[test]
fn made_in_the_window_and_inserted() {
    isolated("snippets::made_in_the_window_and_inserted", || {
        let mut ui = open("main.rs", "    ");
        window(&mut ui);
        ui.shot("snippets-empty");
        click(&mut ui, "New");
        typed(&mut ui, "fnn");
        click(&mut ui, "Name:");
        ui.type_text("Function");
        click(&mut ui, "Text");
        ui.type_text("fn ${1:name}($2) {\n\t$1();\n\t$0\n}");
        ui.shot("snippets-window");
        // a second one with the buttons
        click(&mut ui, "New");
        typed(&mut ui, "br");
        click(&mut ui, "Text");
        ui.type_text("a");
        click(&mut ui, "Add Place");
        ui.type_text("x");
        assert_eq!(ui.app().snippets.own[1].body, "a${1:x}");
        assert_eq!(ui.app().snippets.own[1].languages, ["rust"]);
        click(&mut ui, "Close");
        ui.settle();
        let text = crate::app::read_config("snippets.json").unwrap();
        assert!(text.contains("\"prefix\": \"fnn\""), "{text}");
        assert!(text.contains("\"scope\": \"rust\""), "{text}");

        // with the completion list open or not
        ui.app().tab().view.focus = true;
        ui.settle();
        typed(&mut ui, "fnn");
        ui.key(NONE, Key::Tab);
        let start = "    fn [name]() {\n    \t[name]();\n    \t\n    }";
        assert_eq!(shown(&mut ui), start);
        ui.shot("snippets-places");
        typed(&mut ui, "go");
        ui.key(NONE, Key::Tab);
        typed(&mut ui, "a");
        ui.key(Modifiers::SHIFT, Key::Tab);
        assert_eq!(
            shown(&mut ui),
            "    fn [go](a) {\n    \t[go]();\n    \t\n    }"
        );
        ui.key(NONE, Key::Tab);
        ui.key(NONE, Key::Tab);
        assert_eq!(
            shown(&mut ui),
            "    fn go(a) {\n    \tgo();\n    \t[]\n    }"
        );
        assert!(!session(&mut ui));
        // Tab indents again
        let before = ui.text();
        ui.key(NONE, Key::Tab);
        assert_ne!(ui.text(), before);
        // one Undo for a snippet, and Esc leaves it
        let before = ui.text();
        typed(&mut ui, "br");
        ui.key(NONE, Key::Tab);
        assert!(session(&mut ui));
        ui.key(NONE, Key::Escape);
        assert!(!session(&mut ui));
        ui.app().doc().undo();
        assert_eq!(ui.text().len(), before.len() + 2);

        // read again at the next start, and not for another language
        let mut ui = open("other.rs", "");
        typed(&mut ui, "br");
        ui.key(NONE, Key::Tab);
        assert_eq!(shown(&mut ui), "a[x]");
        let mut ui = open("other.lua", "");
        typed(&mut ui, "br");
        ui.key(NONE, Key::Tab);
        assert!(ui.text().starts_with("br"), "{}", ui.text());
    });
}

fn own(ui: &mut Ui, json: &str) {
    crate::app::write_config("snippets.json", json).unwrap();
    crate::snippets::reload(ui.app());
    ui.settle();
}

#[test]
fn completion_list_choices_and_palette() {
    isolated("snippets::completion_list_choices_and_palette", || {
        let mut ui = open("text.sql", "");
        own(
            &mut ui,
            r#"{ "Row count": {"prefix": "countall", "body": "SELECT COUNT(*) FROM ${1|one,two|} $0"} }"#,
        );
        typed(&mut ui, "COUNTA");
        let list = ui.app().tab().view.lsp.completion.clone().unwrap();
        assert_eq!(list.entries[0].label, "countall");
        assert_eq!(list.entries[0].detail.as_deref(), Some("Row count"));
        ui.shot("snippets-list");
        ui.key(NONE, Key::Enter);
        assert_eq!(shown(&mut ui), "SELECT COUNT(*) FROM [one] ");
        // the choices of the place
        let list = ui.app().tab().view.lsp.completion.clone().unwrap();
        assert_eq!(list.entries.len(), 2);
        ui.shot("snippets-choices");
        ui.key(NONE, Key::ArrowDown);
        ui.key(NONE, Key::Enter);
        assert_eq!(shown(&mut ui), "SELECT COUNT(*) FROM two[] ");
        ui.key(NONE, Key::Tab);
        assert_eq!(shown(&mut ui), "SELECT COUNT(*) FROM two []");

        // the palette's, over a selection
        ui.app().doc().set_text("x");
        let live = crate::snippets::live_entries(ui.app());
        assert_eq!(live[0].0, "Snippet: Row count (countall)");
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, live[0].1);
        ui.settle();
        assert!(ui.text().contains("COUNT(*)"));
    });
}

#[test]
fn of_extensions() {
    isolated("snippets::of_extensions", || {
        let mut ui = open("page.html", "");
        let dir = ui.app().extensions.store.root.join("installed/toy");
        std::fs::create_dir_all(dir.join("snippets")).unwrap();
        std::fs::write(
            dir.join("extension.toml"),
            "id = \"toy\"\nname = \"Toy\"\nversion = \"1.0.0\"\nschema_version = 1\n\
             snippets = [\"snippets/html.json\", \"snippets/snippets.json\"]\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("snippets/html.json"),
            r#"{"Link": {"prefix": ["lnk"], "body": "<a href=\"$1\">${2:text}</a>$0"}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("snippets/snippets.json"),
            r#"{"Any": {"prefix": "any!", "body": ["one", "two"], "description": "Two lines"}}"#,
        )
        .unwrap();
        ui.app().extensions.store.reload();
        ui.settle();
        typed(&mut ui, "lnk");
        ui.key(NONE, Key::Tab);
        assert_eq!(shown(&mut ui), "<a href=\"[]\">text</a>");
        typed(&mut ui, "u");
        ui.key(NONE, Key::Tab);
        assert_eq!(shown(&mut ui), "<a href=\"u\">[text]</a>");
        ui.key(NONE, Key::Tab);
        typed(&mut ui, " any!");
        ui.key(NONE, Key::Tab);
        let text = ui.text().replace("\r\n", "\n");
        assert_eq!(text, "<a href=\"u\">text</a> one\ntwo");
        // a copy of the user's own comes first
        window(&mut ui);
        click(&mut ui, "Any any!");
        ui.shot("snippets-extension");
        click(&mut ui, "Copy to My Snippets");
        assert_eq!(ui.app().snippets.own[0].body, "one\ntwo");
        ui.app().snippets.own[0].body = "mine".into();
        click(&mut ui, "Duplicate");
        click(&mut ui, "Delete");
        click(&mut ui, "Close");
        ui.app().tab().view.focus = true;
        ui.settle();
        typed(&mut ui, " any!");
        ui.key(NONE, Key::Tab);
        assert!(ui.text().ends_with("two mine"), "{}", ui.text());
    });
}

/// With the engine built into NotepadEX, which completes too.
#[test]
fn beside_a_language_server() {
    isolated("snippets::beside_a_language_server", || {
        let mut ui = open("text.au3", "");
        own(
            &mut ui,
            r#"{ "Greeting": {"prefix": "msgg", "scope": "autoit", "body": "MsgBox(0, \"$1\", \"$2\")"} }"#,
        );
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
        let greeting = |ui: &mut Ui| {
            let list = &ui.app().tab().view.lsp.completion;
            let entries = list.as_ref().map(|l| l.entries.clone());
            entries
                .unwrap_or_default()
                .iter()
                .any(|e| e.label == "msgg")
        };
        wait(&mut ui, &|ui| crate::lsp::builtin_running(ui.app(), id));
        typed(&mut ui, "Msg");
        wait(&mut ui, &greeting);
        typed(&mut ui, "g");
        ui.key(NONE, Key::Enter);
        assert_eq!(shown(&mut ui), "MsgBox(0, \"[]\", \"\")");
        ui.app().doc().set_text("");
        ui.settle();
        typed(&mut ui, "msgg");
        wait(&mut ui, &greeting);
        ui.key(NONE, Key::Tab);
        assert_eq!(shown(&mut ui), "MsgBox(0, \"[]\", \"\")");
    });
}

#[test]
fn in_vim_mode() {
    isolated("snippets::in_vim_mode", || {
        let mut ui = open("a.txt", "");
        own(
            &mut ui,
            r#"{ "Pair": {"prefix": "pp", "body": "(${1:a}, ${2:b}) $1"} }"#,
        );
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, crate::keymap::CMD_VIM_TOGGLE);
        ui.settle();
        ui.type_text("i");
        typed(&mut ui, "pp");
        ui.key(NONE, Key::Tab);
        assert_eq!(shown(&mut ui), "([a], b) [a]");
        typed(&mut ui, "x");
        ui.key(NONE, Key::Tab);
        assert_eq!(shown(&mut ui), "(x, [b]) x");
        typed(&mut ui, "y");
        ui.key(NONE, Key::Escape);
        assert!(!session(&mut ui));
        assert_eq!(ui.text(), "(x, y) x");
    });
}
