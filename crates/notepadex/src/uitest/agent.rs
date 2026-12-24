//! View > Agent Panel: a long job with a stand-in for the user's Ollama.

use super::driver::Ui;
use crate::agent::{self, condense};
use egui::accesskit::Role;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the stand-in was asked: the messages of every request.
type Asked = Arc<Mutex<Vec<Vec<Value>>>>;

/// A server whose model reads `file` in `rounds` steps, then says it is
/// done, and writes "SUMMARY" when it is asked for one.
fn ollama(file: String, rounds: usize) -> (String, Asked) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Asked::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        let mut round = 0;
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
            let answer = if first.contains("/api/tags") {
                json!({ "models": [{ "name": "stand-in" }] })
            } else if first.contains("/api/show") {
                json!({
                    "capabilities": ["completion", "tools"],
                    "model_info": { "general.architecture": "x", "x.context_length": 40_960 },
                })
            } else {
                let v: Value = serde_json::from_slice(&body).unwrap();
                let messages = v["messages"].as_array().unwrap().clone();
                let message = if messages[0]["content"] == condense::PROMPT {
                    json!({ "role": "assistant", "content": "SUMMARY" })
                } else if round == rounds {
                    json!({ "role": "assistant", "content": "All done." })
                } else {
                    round += 1;
                    let start = round * 50;
                    json!({ "role": "assistant", "content": "", "tool_calls": [{ "function": {
                        "name": "read_file",
                        "arguments": { "path": file, "start_line": start, "end_line": start + 49 },
                    } }] })
                };
                log.lock().unwrap().push(messages);
                json!({ "message": message, "done": true, "prompt_eval_count": length / 3, "eval_count": 20 })
            };
            let answer = format!("{answer}\n");
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (url, asked)
}

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn wait(ui: &mut Ui, text: &str) {
    let started = Instant::now();
    while !shows(ui, text) {
        assert!(started.elapsed() < Duration::from_secs(60), "no {text:?}");
        std::thread::sleep(Duration::from_millis(5));
        ui.settle();
    }
}

fn press(ui: &mut Ui, label: &str) {
    let at = ui
        .seen()
        .into_iter()
        .find(|s| s.role == Role::Button && s.label == label && s.enabled)
        .unwrap_or_else(|| panic!("no button {label:?}"));
    ui.click_at(at.rect.center());
    ui.settle();
}

fn open_panel(ui: &mut Ui) {
    let ctx = ui.h.ctx.clone();
    agent::run(ui.app(), &ctx, agent::CMD_AGENT_PANEL);
    ui.settle();
}

/// A job longer than the context window pauses, goes on, is condensed on
/// the way, and is still there after a restart.
#[test]
fn long_jobs() {
    super::isolated("agent::long_jobs", || {
        let dir = super::work_dir();
        let file = dir.join("big.txt");
        let lines: String = (1..=3000)
            .map(|i| format!("line {i} of a file that is much longer than the window\n"))
            .collect();
        std::fs::write(&file, lines).unwrap();
        let (url, asked) = ollama(file.to_string_lossy().into_owned(), 40);
        let settings = json!({ "ollamaUrl": url, "maxToolRounds": 30 });
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            settings.to_string(),
        )
        .unwrap();

        let size = egui::vec2(1200.0, 800.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");
        ui.type_text("Read the whole file");
        ui.settle();
        press(&mut ui, "Send");
        wait(&mut ui, "Paused after 30 tool rounds");
        press(&mut ui, "Continue");
        wait(&mut ui, "All done.");

        let asked = asked.lock().unwrap();
        let summaries = asked
            .iter()
            .filter(|m| m[0]["content"] == condense::PROMPT)
            .count();
        assert!(summaries >= 2, "{summaries} summaries");
        assert_eq!(asked.len() - summaries, 41, "one request a round");
        for m in asked.iter() {
            let size = Value::Array(m.clone()).to_string().len() / 3;
            assert!(size < agent::DEFAULT_CONTEXT as usize, "{size} tokens");
            for (i, x) in m.iter().enumerate() {
                if x["role"] == "tool" {
                    assert!(
                        m[i - 1]["tool_calls"].is_array(),
                        "a result without its call"
                    );
                }
            }
        }
        // after a summary the model still has the request
        let last = asked.last().unwrap();
        let text = last[1]["content"].as_str().unwrap();
        assert!(text.contains("SUMMARY") && text.contains("Read the whole file"));

        // quit, and start again
        agent::on_exit(ui.app());
        drop(ui);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        open_panel(&mut ui);
        press(&mut ui, "History");
        wait(&mut ui, "just now");
        press(&mut ui, "Read the whole file");
        wait(&mut ui, "All done.");
        assert!(shows(&ui, "Conversation condensed"));
        press(&mut ui, "✚ New Thread");
        press(&mut ui, "History");
        press(&mut ui, "✕");
        assert!(shows(&ui, "No earlier threads."));
    });
}

/// What the stand-in for [`several_jobs`] says to a conversation, by its
/// first message and the number of tool results it has. `None`: later.
fn reply(first: &str, results: usize, released: bool) -> Option<Value> {
    let edit = |path: &str, old: &str, new: &str| {
        json!({ "role": "assistant", "content": "", "tool_calls": [{ "function": {
            "name": "edit_file",
            "arguments": { "path": path, "edits": [{ "old_text": old, "new_text": new }] },
        } }] })
    };
    let say = |text: &str| json!({ "role": "assistant", "content": text });
    Some(match (first, results) {
        ("Slow job", 0) if !released => return None,
        ("Slow job", _) => say("The slow one is done."),
        ("Change the top", 0) => edit("app/a.txt", "line 1\n", "top\n"),
        ("Change the top", 1) => {
            json!({ "role": "assistant", "content": "", "tool_calls": [{ "function": {
                "name": "write_file",
                "arguments": { "path": "app/new.txt", "content": "made by the agent\n" },
            } }] })
        }
        ("Change the top", _) => say("The top is changed."),
        _ => say("What?"),
    })
}

/// A server that answers every conversation on its own, the "Slow job"
/// once it is released.
fn many_at_once() -> (String, Arc<std::sync::atomic::AtomicBool>, Asked) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let released = Arc::new(AtomicBool::new(false));
    let go = released.clone();
    let asked = Asked::default();
    let all = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (go, log) = (go.clone(), all.clone());
            std::thread::spawn(move || {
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
                let answer = if first.contains("/api/tags") {
                    json!({ "models": [{ "name": "stand-in" }] })
                } else if first.contains("/api/show") {
                    json!({ "capabilities": ["completion", "tools"] })
                } else {
                    let v: Value = serde_json::from_slice(&body).unwrap();
                    let messages = v["messages"].as_array().unwrap();
                    log.lock().unwrap().push(messages.clone());
                    let of = |role: &str| messages.iter().filter(|m| m["role"] == role).count();
                    let user = messages.iter().find(|m| m["role"] == "user").unwrap();
                    // (without what it mentions)
                    let user = user["content"].as_str().unwrap();
                    let user = user.split(" @").next().unwrap();
                    let message = loop {
                        match reply(user, of("tool"), go.load(Ordering::Relaxed)) {
                            Some(m) => break m,
                            None => std::thread::sleep(Duration::from_millis(5)),
                        }
                    };
                    json!({ "message": message, "done": true, "prompt_eval_count": 9, "eval_count": 9 })
                };
                let answer = format!("{answer}\n");
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            });
        }
    });
    (url, released, asked)
}

/// A second job starts while the first goes on, works in its own copy of
/// the project, and its changes are merged after a review.
#[test]
fn several_jobs() {
    super::isolated("agent::several_jobs", || {
        let app = super::work_dir().join("app");
        std::fs::create_dir_all(&app).unwrap();
        let app = std::fs::canonicalize(app).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&app)
                .args(["-c", "user.name=T", "-c", "user.email=t@localhost"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        let file = app.join("a.txt");
        let text: String = (1..=9).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&file, &text).unwrap();
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        let (url, released, _) = many_at_once();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "ollamaUrl": url }).to_string(),
        )
        .unwrap();

        let size = egui::vec2(1200.0, 1000.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        ui.app().panels.folders = vec![app.clone()];
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");
        assert!(shows(&ui, "In the project"));
        ui.type_text("Slow job");
        ui.settle();
        press(&mut ui, "Send");
        wait(&mut ui, "Generating…");

        // another one while that works: in a copy, by itself
        press(&mut ui, "✚ New Thread");
        assert!(shows(&ui, "Slow job") && shows(&ui, "Working"));
        assert!(shows(&ui, "In its own copy"));
        ui.type_text("Change the top");
        ui.settle();
        ui.shot("agent-second-thread");
        press(&mut ui, "Send");
        wait(&mut ui, "The top is changed.");
        wait(&mut ui, "Review the agent's changes (2)");
        ui.shot("agent-review");
        // nothing asked, and nothing changed in the project or its tabs
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert!(!app.join("new.txt").exists());
        assert_eq!(ui.app().tabs.len(), 1);
        assert!(shows(&ui, "Working"), "the slow job goes on");

        // the user types meanwhile, without saving
        let typed = text.replace("line 9", "typed");
        ui.app().tabs[0].doc.set_text(&typed);
        ui.app().tabs[0].doc.mark_dirty();
        press(&mut ui, "Apply to Project");
        wait(&mut ui, "Applied the changes of 2 files to the project.");
        let merged = typed.replace("line 1\n", "top\n");
        ui.shot("agent-applied");
        assert_eq!(ui.app().tabs[0].doc.text(), merged);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "not saved");
        assert!(app.join("new.txt").exists());

        // taken back, the changes wait again; then they are dropped
        press_soon(&mut ui, "↺ Undo");
        wait(&mut ui, "Review the agent's changes (2)");
        assert_eq!(ui.app().tabs[0].doc.text(), typed);
        assert!(!app.join("new.txt").exists());
        press(&mut ui, "Discard");
        wait(&mut ui, "Discarded the agent's changes.");
        press_soon(&mut ui, "↺ Undo");
        wait(&mut ui, "Review the agent's changes (2)");

        // the first one, all along
        released.store(true, std::sync::atomic::Ordering::Relaxed);
        let started = Instant::now();
        while shows(&ui, "Working") {
            assert!(started.elapsed() < Duration::from_secs(60), "still working");
            std::thread::sleep(Duration::from_millis(5));
            ui.settle();
        }
        press(&mut ui, "History");
        press(&mut ui, "Slow job");
        wait(&mut ui, "The slow one is done.");
        assert!(shows(&ui, "Review changes"), "the other one still waits");

        // after a restart the review is still there
        agent::on_exit(ui.app());
        drop(ui);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        ui.app().panels.folders = vec![app.clone()];
        open_panel(&mut ui);
        wait(&mut ui, "Review changes");
        press(&mut ui, "Change the top");
        wait(&mut ui, "Review the agent's changes (2)");
        press(&mut ui, "Apply to Project");
        wait(&mut ui, "Applied the changes of 2 files to the project.");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.starts_with("top\n"));
    });
}

/// Presses a button once it can be pressed.
fn press_soon(ui: &mut Ui, label: &str) {
    let started = Instant::now();
    while !ui
        .seen()
        .iter()
        .any(|s| s.role == Role::Button && s.label == label && s.enabled)
    {
        assert!(started.elapsed() < Duration::from_secs(60), "no {label:?}");
        std::thread::sleep(Duration::from_millis(5));
        ui.settle();
    }
    press(ui, label);
}

/// Types a message and sends it.
fn say(ui: &mut Ui, text: &str) {
    ui.type_text(text);
    ui.settle();
    press(ui, "Send");
}

/// `@` puts a file into a message, but none with secrets in it; and what
/// the agent changed is accepted, rejected, or the user's own once edited.
#[test]
fn mentions_and_changes() {
    super::isolated("agent::mentions_and_changes", || {
        let app = super::work_dir().join("app");
        std::fs::create_dir_all(&app).unwrap();
        let app = std::fs::canonicalize(app).unwrap();
        let file = app.join("a.txt");
        let text: String = (1..=9).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&file, &text).unwrap();
        std::fs::write(app.join(".env"), "TOKEN=hush\n").unwrap();
        let (url, _, asked) = many_at_once();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "ollamaUrl": url, "alwaysAllow": ["edit_file", "write_file"] }).to_string(),
        )
        .unwrap();
        let size = egui::vec2(1200.0, 1000.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        ui.app().panels.folders = vec![app.clone()];
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");

        // the list under the caret completes it
        ui.type_text("Change the top @a.t");
        ui.settle();
        ui.shot("agent-mention");
        ui.key(egui::Modifiers::NONE, egui::Key::Tab);
        ui.settle();
        assert!(shows(&ui, "Change the top @app/a.txt "));
        press(&mut ui, "Send");
        wait(&mut ui, "The top is changed.");
        let first = asked.lock().unwrap()[0][1]["content"].to_string();
        assert!(first.contains("<file path=") && first.contains("line 9"));

        // a new file: accepted
        assert_eq!(ui.app().tabs.len(), 2);
        press_soon(&mut ui, "Accept");
        assert!(!shows(&ui, "Accept"));
        assert!(app.join("new.txt").exists());
        // an edit: rejected
        ui.app().activate(0);
        ui.settle();
        ui.shot("agent-change-bar");
        assert_eq!(*ui.app().tabs[0].view.agent_lines, [0]);
        press(&mut ui, "Reject");
        assert!(!shows(&ui, "Reject"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert_eq!(ui.app().tabs[0].doc.text(), text);
        assert!(ui.app().tabs[0].view.agent_lines.is_empty());

        // a file with secrets is not sent
        press(&mut ui, "✚ New Thread");
        say(&mut ui, "Change the top @.env");
        wait(&mut ui, "The top is changed.");
        let all = asked.lock().unwrap();
        let last = Value::Array(all.last().unwrap().clone()).to_string();
        assert!(last.contains(".env is not attached") && !last.contains("hush"));
        drop(all);

        // once the user types in it, the change is theirs
        ui.app().activate(0);
        ui.settle();
        assert!(shows(&ui, "Reject"));
        ui.app().tab().doc.insert("mine ");
        ui.settle();
        assert!(!shows(&ui, "Reject"));
        assert!(ui.app().tabs[0].doc.text().contains("mine "));

        // a command
        press(&mut ui, "✚ New Thread");
        say(&mut ui, "/skills");
        assert!(shows(&ui, "There are no skills."));
    });
}

/// Preferences > AI Agent shows the settings, and changes them.
#[test]
fn the_settings_page() {
    super::isolated("agent::the_settings_page", || {
        let (url, _, _) = many_at_once();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        let file = crate::app::config_dir().join("agent.json");
        std::fs::write(&file, json!({ "ollamaUrl": url }).to_string()).unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 900.0));
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");
        let ctx = ui.h.ctx.clone();
        agent::run(ui.app(), &ctx, agent::CMD_AGENT_SETTINGS);
        ui.settle();
        wait(&mut ui, "1 models");
        ui.shot("agent-settings-page");
        assert!(shows(&ui, &url), "the address is shown");
        // into a tab among the panels, and back
        let boxed = |ui: &Ui| {
            let seen = ui.seen();
            let b = seen.iter().find(|s| s.label.contains("Group with panels"));
            b.unwrap().rect.center()
        };
        let at = boxed(&ui);
        ui.click_at(at);
        ui.settle();
        assert!(ui.app().panels.is_open(crate::panels::Panel::Agent));
        assert!(!ui.app().agent.open && agent::is_open(ui.app()));
        let kept: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(kept["dockGrouped"], true);
        press(&mut ui, "Open Panel");
        assert!(!ui.app().dialogs.preferences_open);
        ui.shot("agent-grouped");
        assert!(shows(&ui, "✚ New Thread"));
        agent::run(ui.app(), &ctx, agent::CMD_AGENT_PANEL);
        ui.settle();
        assert!(!agent::is_open(ui.app()));
    });
}
