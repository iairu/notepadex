//! Edit > Inline Assist: the change shows in the document before it is
//! accepted. With a stand-in for the user's Ollama.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::agent;
use egui::{Key, Modifiers};
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TEXT: &str = r#"// Shapes
fn area(w: u32, h: u32) -> u32 {
    let a = w * h;
    a
}

fn describe(w: u32) -> String {
    format!("{w}")
}

fn main() {}
"#;

/// The model's answer: the first half at once, the second when the test
/// says so.
type Answer = Arc<Mutex<(String, String)>>;

fn ollama() -> (String, Answer, Sender<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let answer = Answer::default();
    let (go, wait) = channel();
    let said = answer.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
            stream.write_all(head.as_bytes()).unwrap();
            if first.contains("/api/chat") {
                let (a, b) = said.lock().unwrap().clone();
                let part = |text: &str, done: bool| {
                    let message = json!({ "role": "assistant", "content": text });
                    json!({ "message": message, "done": done }).to_string() + "\n"
                };
                stream.write_all(part(&a, false).as_bytes()).unwrap();
                stream.flush().unwrap();
                let _ = wait.recv();
                let _ = stream.write_all(part(&b, true).as_bytes());
                continue;
            }
            let v = if first.contains("/api/show") {
                json!({ "capabilities": ["completion"] })
            } else {
                json!({ "models": [{ "name": "stand-in" }] })
            };
            stream.write_all(v.to_string().as_bytes()).unwrap();
        }
    });
    (url, answer, go)
}

fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(ui) {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
        ui.frame();
    }
    ui.settle();
}

fn press(ui: &mut Ui, name: &str) {
    let seen = ui.seen();
    let at = seen.iter().find(|s| s.label == name);
    let at = at.unwrap_or_else(|| panic!("no {name}")).rect.center();
    ui.click_at(at);
    ui.settle();
}

fn shows(ui: &Ui, name: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(name) || s.value.contains(name))
}

/// The lines that go, and the new ones under each line (`usize::MAX`: above
/// the first).
fn change(ui: &mut Ui) -> (Vec<usize>, Vec<(usize, String)>) {
    let Some(p) = ui.app().tab().view.proposal.clone() else {
        return Default::default();
    };
    let above = p.above.iter().map(|r| (usize::MAX, r));
    let under = p
        .under
        .iter()
        .flat_map(|(&l, r)| r.iter().map(move |r| (l, r)));
    let text = |r: &crate::proposal::NewRow| r.pieces.iter().map(|p| p.text.as_str()).collect();
    (
        p.removed.keys().copied().collect(),
        above.chain(under).map(|(l, r)| (l, text(r))).collect(),
    )
}

/// Selects `from..to` of the text and asks; the first half of the answer
/// has come.
fn ask(ui: &mut Ui, selected: &str, prompt: &str) {
    let text = ui.text();
    let start = text.find(selected).unwrap();
    ui.app().tab().doc.select(start, start + selected.len());
    let ctx = ui.h.ctx.clone();
    agent::run(ui.app(), &ctx, agent::CMD_INLINE_ASSIST);
    until(ui, "the model", |ui| shows(ui, "stand-in"));
    ui.type_text(prompt);
    ui.settle();
    press(ui, "Generate");
}

fn open(url: &str, dark: bool, name: &str, text: &str) -> Ui {
    std::fs::create_dir_all(crate::app::config_dir()).unwrap();
    let kept = crate::app::config_dir().join("agent.json");
    std::fs::write(&kept, json!({ "ollamaUrl": url }).to_string()).unwrap();
    let file = work_dir().join(name);
    std::fs::write(&file, text).unwrap();
    let mut ui = Ui::sized(dark, &[file], egui::vec2(1100.0, 640.0));
    ui.settle();
    ui
}

#[test]
fn the_change_shows_in_the_document() {
    isolated("inline_assist::the_change_shows_in_the_document", || {
        let (url, answer, go) = ollama();
        let say = |a: &str, b: &str| *answer.lock().unwrap() = (a.into(), b.into());
        for dark in [false, true] {
            let look = if dark { "dark" } else { "light" };
            let mut ui = open(&url, dark, &format!("{look}.rs"), TEXT);
            say(
                "```rust\nfn area(width: u32, height: u32) -> u32 {\n    wid",
                "th * height\n}\n\nfn describe(w: u32) -> String {\n    // in metres\n    format!(\"{w} m\")\n}\n```",
            );
            let selected = &TEXT[TEXT.find("fn area").unwrap()..TEXT.find("\nfn main").unwrap()];
            ask(&mut ui, selected, "Use whole words, and metres");
            until(&mut ui, "a first line", |ui| !change(ui).0.is_empty());
            // the lines it has not come to are not gone
            let (gone, new) = change(&mut ui);
            assert_eq!(gone, [1]);
            assert_eq!(
                new,
                [(1, "fn area(width: u32, height: u32) -> u32 {".to_string())]
            );
            ui.shot(&format!("inline-diff-writing-{look}"));
            go.send(()).unwrap();
            until(&mut ui, "Accept", |ui| shows(ui, "Accept"));
            ui.shot(&format!("inline-diff-{look}"));
            let (gone, new) = change(&mut ui);
            assert_eq!(gone, [1, 2, 3, 7]);
            let lines: Vec<_> = new.iter().map(|(l, t)| (*l, t.trim())).collect();
            assert_eq!(
                lines,
                [
                    (3, "fn area(width: u32, height: u32) -> u32 {"),
                    (3, "width * height"),
                    (7, "// in metres"),
                    (7, "format!(\"{w} m\")"),
                ]
            );
            // in the colours of the language, for screen readers too
            let p = ui.app().tab().view.proposal.clone().unwrap();
            let colours = p.under[&3][0].pieces.iter().filter_map(|p| p.colour);
            assert!(colours.collect::<std::collections::HashSet<_>>().len() > 1);
            assert!(shows(&ui, "4 lines added, 4 removed"));
            // it is only offered
            assert_eq!(ui.text(), TEXT);
            // the prompt is under the change, and covers none of it
            let view = &ui.app().tab().view;
            let (lay, row_h) = (view.layout.clone().unwrap().1, view.note_room.row_h);
            assert_eq!(lay.note_rows(3), 2);
            assert!(lay.note_rows(8) as f32 * row_h > 60.0);

            // typing above moves it along
            ui.app()
                .tab()
                .doc
                .apply_remote_edits(&[(0..0, "// more\n".into())]);
            ui.settle();
            assert_eq!(change(&mut ui).0, [2, 3, 4, 8]);
            ui.key(Modifiers::COMMAND, Key::Enter);
            ui.settle();
            let now = ui.text();
            assert!(
                now.starts_with("// more\n// Shapes\nfn area(width"),
                "{now}"
            );
            assert!(now.ends_with("{w} m\")\n}\n\nfn main() {}\n"), "{now}");
            assert!(ui.app().tab().view.proposal.is_none());
            ui.shot(&format!("inline-diff-accepted-{look}"));
        }
    });
}

#[test]
fn a_change_is_rejected_and_inserted() {
    isolated("inline_assist::a_change_is_rejected_and_inserted", || {
        let (url, answer, go) = ollama();
        let say = |a: &str, b: &str| *answer.lock().unwrap() = (a.into(), b.into());
        let mut ui = open(&url, true, "a.rs", TEXT);
        // new lines above the first one
        say("```\n// Licence: MIT\n", "// Shapes\n```");
        ask(&mut ui, "// Shapes\n", "Add a licence");
        go.send(()).unwrap();
        until(&mut ui, "Accept", |ui| shows(ui, "Accept"));
        let above = (
            Vec::new(),
            vec![(usize::MAX, "// Licence: MIT".to_string())],
        );
        assert_eq!(change(&mut ui), above);
        ui.shot("inline-diff-above");
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        assert!(!shows(&ui, "Accept") && ui.app().tab().view.proposal.is_none());
        assert_eq!(ui.text(), TEXT);

        // in the middle of a line, with nothing selected
        say("```\n, d: u32", "\n```");
        let at = TEXT.find(") -> String").unwrap();
        ui.app().tab().doc.set_caret(at, false);
        ask_here(&mut ui, "One more");
        go.send(()).unwrap();
        until(&mut ui, "Accept", |ui| shows(ui, "Accept"));
        let line = "fn describe(w: u32, d: u32) -> String {".to_string();
        assert_eq!(change(&mut ui), (vec![6], vec![(6, line)]));
        ui.shot("inline-diff-insert");
        press(&mut ui, "Accept");
        assert!(ui
            .text()
            .contains("fn describe(w: u32, d: u32) -> String {\n"));
    });
}

fn ask_here(ui: &mut Ui, prompt: &str) {
    let ctx = ui.h.ctx.clone();
    agent::run(ui.app(), &ctx, agent::CMD_INLINE_ASSIST);
    until(ui, "the model", |ui| shows(ui, "stand-in"));
    ui.type_text(prompt);
    ui.settle();
    press(ui, "Generate");
}

/// A change longer than the screen: the prompt stays in reach, and the
/// text scrolls to the change.
#[test]
fn a_long_change_can_be_looked_through() {
    isolated("inline_assist::a_long_change_can_be_looked_through", || {
        let (url, answer, go) = ollama();
        let line = |n: usize| format!("let value_{n} = {n};\n");
        let text: String = (0..120).map(line).collect();
        let new = text
            .replace("value_10 ", "ten ")
            .replace("value_100 ", "hundred ");
        *answer.lock().unwrap() = ("```\n".into(), format!("{new}```"));
        for wrap in [false, true] {
            let mut ui = open(&url, false, "long.rs", &text);
            ui.app().tab().doc.select_all();
            if wrap {
                ui.app().settings.word_wrap = true;
            }
            ask_here(&mut ui, "Write two out");
            go.send(()).unwrap();
            until(&mut ui, "Accept", |ui| shows(ui, "Accept"));
            assert_eq!(change(&mut ui).0, [10, 100]);
            let on_screen = |ui: &mut Ui, line: usize| {
                let (a, b) = ui.app().tab().view.visible_lines;
                (a..b).contains(&line)
            };
            assert!(on_screen(&mut ui, 10));
            ui.shot("inline-diff-long");
            press(&mut ui, "\u{25B2}");
            assert!(on_screen(&mut ui, 100));
            press(&mut ui, "\u{25BC}");
            assert!(on_screen(&mut ui, 10));
            press(&mut ui, "Reject");
            assert_eq!(ui.text(), text);
        }
    });
}

/// In a note that is shown rendered, the lines that change show their
/// source, and a password in the new text stays hidden.
#[test]
fn a_note_shows_its_change_too() {
    isolated("inline_assist::a_note_shows_its_change_too", || {
        let (url, answer, go) = ollama();
        let secret = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
        *answer.lock().unwrap() = (
            "```\nSome **very bold** text.\n".into(),
            format!("The key: {secret}\n```"),
        );
        let text = "# Title\n\nSome **bold** text.\n\nThe end.\n";
        let mut ui = open(&url, false, "note.md", text);
        let id = ui.app().tab().id;
        ui.app().live_markdown.tabs.insert(id, true);
        ui.app().hide_secrets = true;
        ui.settle();
        assert!(ui.app().tab().view.live_md.is_some());
        ui.app().tab().doc.select(9, 30);
        ask_here(&mut ui, "Bolder");
        go.send(()).unwrap();
        until(&mut ui, "Accept", |ui| shows(ui, "Accept"));
        // the caret elsewhere: the source stays in sight
        ui.app().tab().doc.set_caret(0, false);
        ui.settle();
        ui.shot("inline-diff-note");
        let (gone, new) = change(&mut ui);
        assert_eq!(gone, [2]);
        assert_eq!(new[0], (2, "Some **very bold** text.".to_string()));
        assert!(new[1].1.starts_with("The key: ***"), "{new:?}");
        assert!(!shows(&ui, &secret));
        let raw = ui
            .app()
            .tab()
            .view
            .live_md
            .as_ref()
            .unwrap()
            .laid_raw
            .clone();
        assert!(raw.iter().any(|r| r.0 <= 2 && r.1 >= 2), "{raw:?}");
        press(&mut ui, "Accept");
        assert!(ui.text().contains(&secret));
    });
}
