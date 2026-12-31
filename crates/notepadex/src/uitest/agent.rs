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
            let named = serde_json::from_slice::<Value>(&body).unwrap_or_default();
            let model = named["model"].as_str().unwrap_or("stand-in");
            let status = if model == "stand-in" {
                "200 OK"
            } else {
                "404 Not Found"
            };
            let answer = if first.contains("/api/tags") {
                json!({ "models": [{ "name": "stand-in" }] })
            } else if model != "stand-in" {
                json!({ "error": format!("model '{model}' not found") })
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
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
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
        if started.elapsed() >= Duration::from_secs(60) {
            let seen: Vec<String> = ui.seen().into_iter().map(|s| s.label + &s.value).collect();
            panic!("no {text:?} in {seen:#?}");
        }
        std::thread::sleep(Duration::from_millis(5));
        ui.settle();
    }
}

fn press(ui: &mut Ui, label: &str) {
    let find = |ui: &Ui| {
        ui.seen()
            .into_iter()
            .find(|s| s.role == Role::Button && s.label == label && s.enabled)
            .unwrap_or_else(|| panic!("no button {label:?}"))
            .rect
    };
    // (the thread may still be scrolling to its end)
    let mut at = find(ui);
    let started = Instant::now();
    loop {
        ui.settle();
        let now = find(ui);
        if now == at {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{label:?} moves"
        );
        at = now;
    }
    ui.click_at(at.center());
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
                    let user = user.split("\n\n<").next().unwrap();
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
        let app = nex_core::fs::canonicalize(&app).unwrap();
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
        let app = nex_core::fs::canonicalize(&app).unwrap();
        let file = app.join("a.txt");
        let text: String = (1..=9).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&file, &text).unwrap();
        std::fs::write(app.join(".env"), "TOKEN=FAKE_SECRET\n").unwrap();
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
        assert!(last.contains(".env is not attached") && !last.contains("FAKE_SECRET"));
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

/// The active document goes with every message: a model with tools is told
/// how to read it, one without them gets its text, saved or not, but none
/// that may hold secrets.
#[test]
fn the_document_in_front() {
    super::isolated("agent::the_document_in_front", || {
        let app = super::work_dir().join("app");
        std::fs::create_dir_all(&app).unwrap();
        let app = nex_core::fs::canonicalize(&app).unwrap();
        let (readme, notes, env) = (
            app.join("README.md"),
            app.join("notes.md"),
            app.join(".env"),
        );
        std::fs::write(&readme, "about the project\n").unwrap();
        std::fs::write(&notes, "as saved\n").unwrap();
        std::fs::write(&env, "TOKEN=FAKE_SECRET\n").unwrap();
        let (url, _, asked) = many_at_once();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "ollamaUrl": url }).to_string(),
        )
        .unwrap();
        let size = egui::vec2(1200.0, 1000.0);
        let mut ui = Ui::sized(false, &[readme, notes, env], size);
        ui.app().panels.folders = vec![app.clone()];
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");
        let ask = |ui: &mut Ui, tab: &str| -> String {
            let i = ui.app().tabs.iter().position(|t| t.name() == tab);
            ui.app().activate(i.unwrap());
            ui.settle();
            let before = asked.lock().unwrap().len();
            say_to(ui, "Summarize the document");
            let started = Instant::now();
            while asked.lock().unwrap().len() == before || ui.app().agent.at_work() {
                assert!(started.elapsed() < Duration::from_secs(60), "no answer");
                std::thread::sleep(Duration::from_millis(5));
                ui.settle();
            }
            let all = asked.lock().unwrap();
            let last = all.last().unwrap().last().unwrap();
            last["content"].as_str().unwrap().to_string()
        };

        let got = ask(&mut ui, "notes.md");
        let id = ui.app().tab().id;
        assert!(got.contains("notes.md (path: app/notes.md)"), "{got}");
        assert!(got.contains(&format!("read_document (document: {id})")));
        assert!(!got.contains("as saved") && !got.contains("README.md ("));

        ui.app().agent.settings.profile = agent::tools::Profile::Minimal;
        ui.app().tab().doc.insert("typed since ");
        let got = ask(&mut ui, "notes.md");
        assert!(got.contains("with unsaved changes"), "{got}");
        assert!(got.contains("typed since as saved"), "{got}");
        let got = ask(&mut ui, "notes.md");
        assert!(got.contains("has not changed") && !got.contains("as saved"));
        let got = ask(&mut ui, ".env");
        assert!(got.contains("Its text is not attached") && !got.contains("FAKE_SECRET"));
        ui.app().new_document();
        ui.app().tab().doc.insert("never saved");
        let name = ui.app().tab().name();
        let got = ask(&mut ui, &name);
        assert!(got.contains("untitled") && got.contains("never saved"));
    });
}

/// An external agent is told the active document by its path, and gets the
/// text that is not in the file.
#[cfg(unix)]
#[test]
fn external_agents_know_the_document() {
    const AGENT: &str = r#"
say() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) say "\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}" ;;
    *'"session/new"'*) say "\"id\":$id,\"result\":{\"sessionId\":\"s1\"}" ;;
    *'"session/prompt"'*)
      printf '%s\n' "$line" >> "$1"
      say "\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}" ;;
  esac
done
"#;
    super::isolated("agent::external_agents_know_the_document", || {
        let app = super::work_dir().join("app");
        std::fs::create_dir_all(app.join("docs")).unwrap();
        let app = nex_core::fs::canonicalize(&app).unwrap();
        let (file, script) = (app.join("docs/a.md"), super::work_dir().join("agent.sh"));
        // (the agent may write in the project)
        let log = app.join("asked.log");
        std::fs::write(&file, "as saved\n").unwrap();
        std::fs::write(&script, AGENT).unwrap();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({
                "externalAgent": "custom:Script",
                "externalAgents": [{
                    "id": "custom:Script", "name": "Script", "command": "sh",
                    "args": [script, log],
                }],
                "ollamaUrl": "http://127.0.0.1:9",
            })
            .to_string(),
        )
        .unwrap();
        let size = egui::vec2(1200.0, 1000.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        ui.app().panels.folders = vec![app.clone()];
        open_panel(&mut ui);
        let ask = |ui: &mut Ui, n: usize| -> String {
            say_to(ui, "Summarize the document");
            let started = Instant::now();
            loop {
                let asked = std::fs::read_to_string(&log).unwrap_or_default();
                if asked.lines().count() == n && !ui.app().agent.at_work() {
                    let v: Value = serde_json::from_str(asked.lines().last().unwrap()).unwrap();
                    let text = &v["params"]["prompt"][0]["text"];
                    return text.as_str().unwrap().to_string();
                }
                assert!(started.elapsed() < Duration::from_secs(60), "no prompt");
                std::thread::sleep(Duration::from_millis(5));
                ui.settle();
            }
        };
        let got = ask(&mut ui, 1);
        assert!(
            got.contains("a.md (path in your working folder: docs/a.md)"),
            "{got}"
        );
        assert!(!got.contains("as saved"), "it opens the file itself");
        let secret = &format!("ghp_FAKESECRET{}", "a1B2c3D4e5F6G".repeat(2));
        ui.app().tab().doc.insert(&format!("typed {secret} "));
        let got = ask(&mut ui, 2);
        assert!(got.contains("typed ") && got.contains("as saved"), "{got}");
        assert!(!got.contains(secret), "{got}");
        let got = ask(&mut ui, 3);
        assert!(got.contains("has not changed") && !got.contains("as saved"));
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
        wait(&mut ui, "1 model");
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
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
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

/// Turns an unsafe option on, as a user does.
fn allow_risk(ui: &mut Ui, title: &str, phrase: &str) {
    press(ui, &format!("Turn On: {title}"));
    ui.settle();
    ui.type_text(phrase);
    ui.settle();
    press(ui, "Turn On");
    wait(ui, &format!("Turn Off: {title}"));
}

fn open_unsafe(ui: &mut Ui) {
    let ctx = ui.h.ctx.clone();
    agent::run(ui.app(), &ctx, agent::CMD_AGENT_SETTINGS);
    ui.settle();
    press(ui, "Unsafe Options...");
    ui.settle();
}

/// The unsafe options are off, whatever the settings files say, until
/// their words are typed; then `@` attaches a file with secrets, and Reject
/// takes back the user's edits too.
#[test]
fn unsafe_options_are_typed() {
    use agent::unsafe_options::{allowed, Risk};
    super::isolated("agent::unsafe_options_are_typed", || {
        let app = super::work_dir().join("app");
        std::fs::create_dir_all(&app).unwrap();
        let app = nex_core::fs::canonicalize(&app).unwrap();
        let file = app.join("a.txt");
        std::fs::write(&file, "line 1\nline 2\n").unwrap();
        std::fs::write(
            app.join(".env"),
            format!("TOKEN={}\n", "FAKESECRET-Zx81qPw7Lk29"),
        )
        .unwrap();
        let (url, _, asked) = many_at_once();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({
                "ollamaUrl": url, "alwaysAllow": ["edit_file", "write_file"],
                "overwrite": true, "send-secrets": true,
                "agent-unsafe-options": "overwrite,send-secrets",
            })
            .to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&file),
            egui::vec2(1200.0, 1000.0),
        );
        ui.app().panels.folders = vec![app.clone()];
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");
        assert!(Risk::ALL.into_iter().all(|r| !allowed(r)));
        assert!(!shows(&ui, "Unsafe Options"));

        open_unsafe(&mut ui);
        let title = Risk::SendSecrets.title();
        press(&mut ui, &format!("Turn On: {title}"));
        ui.settle();
        ui.shot("agent-unsafe-options");
        // (pasted, or something else)
        let paste = egui::Event::Paste(Risk::SendSecrets.phrase().into());
        ui.h.event(paste);
        ui.settle();
        ui.key(egui::Modifiers::NONE, egui::Key::Enter);
        ui.settle();
        assert!(!allowed(Risk::SendSecrets));
        press(&mut ui, "Cancel");
        press(&mut ui, &format!("Turn On: {title}"));
        ui.settle();
        ui.type_text("yes");
        ui.key(egui::Modifiers::NONE, egui::Key::Enter);
        ui.settle();
        assert!(!allowed(Risk::SendSecrets));
        press(&mut ui, "Cancel");

        allow_risk(&mut ui, title, Risk::SendSecrets.phrase());
        assert!(allowed(Risk::SendSecrets) && !allowed(Risk::Overwrite));
        allow_risk(&mut ui, Risk::Overwrite.title(), Risk::Overwrite.phrase());
        ui.shot("agent-unsafe-options-on");
        ui.app().dialogs.preferences_open = false;
        ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        ui.settle();
        assert!(shows(&ui, "Unsafe Options: 2"), "the panel says so");

        press(&mut ui, "✚ New Thread");
        say(&mut ui, "Change the top @.env");
        wait(&mut ui, "The top is changed.");
        let sent = asked.lock().unwrap().last().unwrap().clone();
        assert!(Value::Array(sent)
            .to_string()
            .contains("FAKESECRET-Zx81qPw7Lk29"));

        // the bar stays, and Reject takes back both
        ui.app().activate(0);
        ui.settle();
        ui.app().tab().doc.insert("mine ");
        ui.settle();
        press(&mut ui, "Reject");
        assert_eq!(ui.app().tabs[0].doc.text(), "line 1\nline 2\n");

        // off again without words
        open_unsafe(&mut ui);
        press(&mut ui, &format!("Turn Off: {title}"));
        assert!(!allowed(Risk::SendSecrets) && allowed(Risk::Overwrite));
    });
}

/// An external agent that asks before it changes a file waits for the user,
/// and only goes on by itself, over unsaved edits, when both are allowed.
#[cfg(unix)]
#[test]
fn external_agents_ask() {
    use agent::unsafe_options::Risk;
    const AGENT: &str = r#"
say() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) say "\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}" ;;
    *'"session/new"'*) say "\"id\":$id,\"result\":{\"sessionId\":\"s1\"}" ;;
    *'"session/prompt"'*)
      say '"id":"p1","method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":"t1","title":"Write it","kind":"edit"},"options":[{"optionId":"no","name":"Refuse it","kind":"reject_once"},{"optionId":"yes","name":"Go on then","kind":"allow_once"}]}'
      read -r answer
      case "$answer" in *'"yes"'*) echo "from the agent" > "$1"; sleep 4 ;; esac
      say "\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}" ;;
  esac
done
"#;
    super::isolated("agent::external_agents_ask", || {
        let app = super::work_dir().join("app");
        std::fs::create_dir_all(&app).unwrap();
        let app = nex_core::fs::canonicalize(&app).unwrap();
        let (file, script) = (app.join("a.txt"), super::work_dir().join("agent.sh"));
        std::fs::write(&file, "line 1\n").unwrap();
        std::fs::write(&script, AGENT).unwrap();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({
                "externalAgent": "custom:Script",
                "externalAgents": [{
                    "id": "custom:Script", "name": "Script", "command": "sh",
                    "args": [script, file],
                }],
                "ollamaUrl": "http://127.0.0.1:9",
            })
            .to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&file),
            egui::vec2(1200.0, 1000.0),
        );
        ui.app().panels.folders = vec![app.clone()];
        open_panel(&mut ui);
        ui.app().tab().doc.insert("mine ");
        say_to(&mut ui, "Write");
        wait(&mut ui, "Go on then");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "line 1\n");
        press(&mut ui, "Refuse it");

        open_unsafe(&mut ui);
        for r in [Risk::AllowRequests, Risk::Overwrite] {
            allow_risk(&mut ui, r.title(), r.phrase());
        }
        ui.app().dialogs.preferences_open = false;
        ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        ui.settle();
        say_to(&mut ui, "Write again");
        let started = Instant::now();
        while ui.app().tabs[0].doc.text() != "from the agent\n" {
            assert!(started.elapsed() < Duration::from_secs(20), "not reloaded");
            assert!(!shows(&ui, "Go on then"), "nothing is asked");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
    });
}

/// Types into the panel's field, wherever the focus is, and sends it.
fn say_to(ui: &mut Ui, text: &str) {
    let field = ui
        .seen()
        .into_iter()
        .filter(|s| matches!(s.role, Role::MultilineTextInput | Role::TextInput))
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .unwrap();
    ui.click_at(field.rect.center());
    say(ui, text);
}

/// Opens the list with `shown` on it, and picks `item`.
#[cfg(unix)]
fn pick(ui: &mut Ui, shown: &str, item: &str) {
    let find = |ui: &Ui, role: Option<Role>, text: &str| {
        let seen = ui.seen();
        let mut fits = seen.iter().filter(|s| {
            (s.label.starts_with(text) || s.value.starts_with(text))
                && role.is_none_or(|r| r == s.role)
        });
        let found = fits.next_back();
        found
            .unwrap_or_else(|| panic!("no {text:?} in {seen:#?}"))
            .rect
            .center()
    };
    let at = find(ui, Some(Role::ComboBox), shown);
    ui.click_at(at);
    ui.settle();
    let at = find(ui, None, item);
    ui.click_at(at);
    ui.settle();
}

/// A model or agent that cannot be used is said in the thread: when it is
/// picked, and when a message is sent to it.
#[cfg(unix)]
#[test]
fn unusable_models_are_told() {
    super::isolated("agent::unusable_models_are_told", || {
        let (url, asked) = ollama(String::new(), 0);
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        let file = crate::app::config_dir().join("agent.json");
        std::fs::write(
            &file,
            json!({
                "ollamaUrl": url, "model": "gone:1b",
                "externalAgents": [{ "name": "Missing", "command": "no-such-agent", "args": [] }],
            })
            .to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 1000.0));
        open_panel(&mut ui);
        wait(&mut ui, "ollama pull gone:1b");
        assert!(shows(&ui, "gone:1b cannot be used now."));
        ui.shot("agent-not-installed");
        // it stays picked, and a message to it says so too
        say_to(&mut ui, "Hello");
        wait(&mut ui, "ollama pull gone:1b");
        assert!(!shows(&ui, "cannot be used now") && asked.lock().unwrap().is_empty());

        pick(&mut ui, "gone:1b", "Missing");
        wait(&mut ui, "Missing cannot be used now.");
        assert!(shows(&ui, "Cannot start no-such-agent"));
        ui.shot("agent-not-found");
        say_to(&mut ui, "Hello");
        wait(&mut ui, "Missing: Cannot start no-such-agent");

        // one that works says nothing
        pick(&mut ui, "Missing", "stand-in");
        let started = Instant::now();
        while shows(&ui, "Checking") {
            assert!(started.elapsed() < Duration::from_secs(20));
            ui.settle();
        }
        assert!(!shows(&ui, "cannot be used now"));
        say_to(&mut ui, "Hello");
        wait(&mut ui, "All done.");

        // the server is gone
        ui.app().agent.settings.url = "http://127.0.0.1:9".into();
        pick(&mut ui, "stand-in", "stand-in");
        wait(&mut ui, "Cannot reach Ollama at http://127.0.0.1:9");
        ui.shot("agent-not-reached");
    });
}

/// The models of an external agent are listed when it is picked; the one
/// chosen is used from the first message on, and kept.
#[cfg(unix)]
#[test]
fn external_agents_have_models() {
    const AGENT: &str = r#"
say() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
model=small
options() { printf '"configOptions":[{"id":"llm","name":"Model","category":"model","type":"select","currentValue":"%s","options":[{"value":"small","name":"Small One","description":"Fast"},{"value":"big","name":"Big One","description":"Thinks longer"},{"value":"paid","name":"Paid One"}]}]' "$model"; }
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  echo "$line" >> "$1"
  case "$line" in
    *'"initialize"'*) say "\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}" ;;
    *'"session/new"'*) say "\"id\":$id,\"result\":{\"sessionId\":\"s$id\",$(options)}" ;;
    *'"session/set_config_option"'*'"paid"'*) say "\"id\":$id,\"error\":{\"code\":-32603,\"message\":\"No subscription\"}" ;;
    *'"session/set_config_option"'*) model=big; say "\"id\":$id,\"result\":{$(options)}" ;;
    *'"session/prompt"'*)
      sid=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      say "\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"I am $model.\"}}}"
      say "\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}" ;;
  esac
done
"#;
    super::isolated("agent::external_agents_have_models", || {
        let work = super::work_dir().join("app");
        std::fs::create_dir_all(&work).unwrap();
        let work = nex_core::fs::canonicalize(&work).unwrap();
        let (log, script) = (work.join("log.txt"), work.join("agent.sh"));
        std::fs::write(&script, AGENT).unwrap();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        let file = crate::app::config_dir().join("agent.json");
        let settings = json!({
            "externalAgents": [{ "name": "Script", "command": "sh", "args": [script, log] }],
            "ollamaUrl": "http://127.0.0.1:9",
        });
        std::fs::write(&file, settings.to_string()).unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 1000.0));
        ui.app().panels.folders = vec![work.clone()];
        open_panel(&mut ui);
        pick(&mut ui, "Choose a model", "Script");
        wait(&mut ui, "Small One");
        let kept = |file: &std::path::Path| -> Value {
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
        };

        // one it refuses is said at once, and not kept
        pick(&mut ui, "Small One", "Paid One");
        wait(
            &mut ui,
            "Script cannot use the model Paid One: No subscription",
        );
        assert_eq!(kept(&file)["externalAgentModels"], json!({}));

        pick(&mut ui, "Small One", "Big One");
        assert!(!shows(&ui, "cannot use the model"));
        let list = ui.seen();
        let big = list.iter().find(|s| {
            s.role == Role::ComboBox && (s.label.contains("Big One") || s.value.contains("Big One"))
        });
        let at = big.expect("the model picked is shown").rect.center();
        ui.click_at(at);
        ui.settle();
        ui.shot("agent-own-models");
        ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        ui.settle();
        say_to(&mut ui, "Who are you?");
        wait(&mut ui, "I am big.");
        assert_eq!(kept(&file)["externalAgentModels"]["custom:Script"], "big");
        let asked = std::fs::read_to_string(&log).unwrap();
        assert_eq!(asked.matches("session/new").count(), 1, "{asked}");

        // in a session that goes on
        pick(&mut ui, "Big One", "Paid One");
        wait(
            &mut ui,
            "Script cannot use the model Paid One: No subscription",
        );
        say_to(&mut ui, "And now?");
        ui.settle();
        let started = Instant::now();
        while std::fs::read_to_string(&log)
            .unwrap()
            .matches("session/prompt")
            .count()
            < 2
        {
            assert!(started.elapsed() < Duration::from_secs(20), "not sent");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
    });
}

/// Inline Assist has the panel's lists of agents and models. An agent
/// answers it with a diff, can be signed in to there, and changes no file.
#[cfg(unix)]
#[test]
fn inline_assist_has_agents() {
    const AGENT: &str = r#"
say() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
model=small
signed=no
options() { printf '"configOptions":[{"id":"mode","category":"mode","type":"select","currentValue":"%s","options":[{"value":"default","name":"Manual"},{"value":"acceptEdits","name":"Edit"}]},{"id":"llm","category":"model","type":"select","currentValue":"%s","options":[{"value":"small","name":"Small One"},{"value":"big","name":"Big One"}]}]' "$1" "$model"; }
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  sid=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
  echo "$line" >> "$1"
  case "$line" in
    *'"initialize"'*) say "\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"sessionCapabilities\":{\"close\":{}}},\"authMethods\":[{\"id\":\"web\",\"name\":\"Log in here\"}]}" ;;
    *'"session/new"'*) say "\"id\":$id,\"result\":{\"sessionId\":\"s$id\",$(options acceptEdits)}" ;;
    *'"session/set_config_option"'*'"big"'*) model=big; say "\"id\":$id,\"result\":{$(options default)}" ;;
    *'"session/set_config_option"'*) say "\"id\":$id,\"result\":{$(options default)}" ;;
    *'"authenticate"'*) signed=yes; say "\"id\":$id,\"result\":{}" ;;
    *'"session/close"'*) say "\"id\":$id,\"result\":{}" ;;
    *'"session/prompt"'*'change the file'*)
      say "\"id\":\"p1\",\"method\":\"session/request_permission\",\"params\":{\"sessionId\":\"$sid\",\"toolCall\":{\"toolCallId\":\"t1\",\"title\":\"Write a.txt\",\"kind\":\"edit\"},\"options\":[{\"optionId\":\"yes\",\"name\":\"Yes\",\"kind\":\"allow_once\"},{\"optionId\":\"no\",\"name\":\"No\",\"kind\":\"reject_once\"}]}"
      read -r answer
      echo "$answer" >> "$1"
      say "\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"t1\",\"status\":\"failed\"}}"
      say "\"id\":$id,\"result\":{\"stopReason\":\"cancelled\"}" ;;
    *'"session/prompt"'*)
      if [ $signed = no ]; then
        say "\"id\":$id,\"error\":{\"code\":-32000,\"message\":\"Authentication required\"}"
      else
        say "\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"\`\`\`\\nfrom $model\\n\`\`\`\"}}}"
        say "\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}"
      fi ;;
  esac
done
"#;
    super::isolated("agent::inline_assist_has_agents", || {
        let work = super::work_dir().join("app");
        std::fs::create_dir_all(&work).unwrap();
        let work = nex_core::fs::canonicalize(&work).unwrap();
        let (log, script) = (work.join("log.txt"), work.join("agent.sh"));
        let file = work.join("a.txt");
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        std::fs::write(&script, AGENT).unwrap();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        let settings = json!({
            "externalAgents": [{ "name": "Script", "command": "sh", "args": [script, log] }],
            "ollamaUrl": "http://127.0.0.1:9",
        });
        let kept = crate::app::config_dir().join("agent.json");
        std::fs::write(&kept, settings.to_string()).unwrap();
        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&file),
            egui::vec2(1200.0, 900.0),
        );
        ui.app().panels.folders = vec![work.clone()];
        let ask = |ui: &mut Ui, prompt: &str| {
            ui.app().tab().doc.select(4, 7);
            let ctx = ui.h.ctx.clone();
            agent::run(ui.app(), &ctx, agent::CMD_INLINE_ASSIST);
            ui.settle();
            if !shows(ui, "Script") {
                pick(ui, "Choose a model", "Script");
                wait(ui, "Small One");
                pick(ui, "Small One", "Big One");
                ui.shot("inline-assist-agent");
            }
            // (the field has the focus again after a pick)
            ui.type_text(prompt);
            ui.settle();
            press(ui, "Generate");
        };
        ask(&mut ui, "Say who you are");
        wait(&mut ui, "Sign in to Script to go on.");
        ui.shot("inline-assist-sign-in");
        press(&mut ui, "Log in here");
        wait(&mut ui, "Accept");
        ui.shot("inline-assist-agent-diff");
        assert_eq!(ui.app().tab().doc.text(), "one\ntwo\nthree\n");
        press(&mut ui, "Accept");
        assert_eq!(ui.app().tab().doc.text(), "one\nfrom big\nthree\n");

        // it asks to change a file: refused, whatever it is told
        ask(&mut ui, "Now change the file");
        wait(&mut ui, "wanted to do more than answer (Write a.txt)");
        ui.shot("inline-assist-refused");
        ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        ui.settle();
        assert!(!shows(&ui, "wanted to do more"));
        let count = |what: &str| std::fs::read_to_string(&log).unwrap().matches(what).count();
        let started = Instant::now();
        while count("session/close") < 2 {
            assert!(started.elapsed() < Duration::from_secs(20), "not closed");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
        let asked = std::fs::read_to_string(&log).unwrap();
        assert!(asked.contains(r#""optionId":"no""#), "{asked}");
        assert!(asked.contains(r#""value":"default""#), "{asked}");
        assert_eq!(count("\"initialize\""), 1, "{asked}");
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&kept).unwrap()).unwrap();
        assert_eq!(kept["externalAgent"], "custom:Script");
        assert_eq!(kept["externalAgentModels"]["custom:Script"], "big");
    });
}

/// An agent goes on running after Inline Assist, with a session opened
/// ahead, also when another one is picked in between. It ends once nothing
/// has used it for as long as the settings say, counted from the last use.
#[cfg(unix)]
#[test]
fn agents_are_kept_for_inline_assist() {
    const AGENT: &str = r#"
echo started >> "$1"
say() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  sid=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
  echo "$line" >> "$1"
  case "$line" in
    *'"initialize"'*) say "\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"sessionCapabilities\":{\"close\":{}}}}" ;;
    *'"session/new"'*) say "\"id\":$id,\"result\":{\"sessionId\":\"s$id\"}" ;;
    *'"session/close"'*) say "\"id\":$id,\"result\":{}" ;;
    *'"session/prompt"'*)
      say "\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"\`\`\`\\nnew\\n\`\`\`\"}}}"
      say "\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}" ;;
  esac
done
echo ended >> "$1"
"#;
    super::isolated("agent::agents_are_kept_for_inline_assist", || {
        let work = super::work_dir().join("app");
        std::fs::create_dir_all(&work).unwrap();
        let work = nex_core::fs::canonicalize(&work).unwrap();
        let (one, two) = (work.join("one.txt"), work.join("two.txt"));
        let (script, file) = (work.join("agent.sh"), work.join("a.txt"));
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        std::fs::write(&script, AGENT).unwrap();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        let settings = json!({
            "externalAgents": [
                { "name": "First", "command": "sh", "args": [script, one] },
                { "name": "Second", "command": "sh", "args": [script, two] },
            ],
            "externalAgent": "custom:First",
            "keepAgentMinutes": 1,
            "ollamaUrl": "http://127.0.0.1:9",
        });
        let kept = crate::app::config_dir().join("agent.json");
        std::fs::write(kept, settings.to_string()).unwrap();
        let files = std::slice::from_ref(&file);
        let mut ui = Ui::sized(false, files, egui::vec2(1200.0, 900.0));
        ui.app().panels.folders = vec![work];
        let count = |log: &std::path::Path, what: &str| {
            let log = std::fs::read_to_string(log).unwrap_or_default();
            log.matches(what).count()
        };
        #[track_caller]
        fn until(ui: &mut Ui, what: &str, done: impl Fn() -> bool) {
            let started = Instant::now();
            while !done() {
                assert!(started.elapsed() < Duration::from_secs(20), "never: {what}");
                std::thread::sleep(Duration::from_millis(20));
                ui.frame();
            }
        }
        let open = |ui: &mut Ui| {
            ui.app().tab().doc.select(4, 7);
            let ctx = ui.h.ctx.clone();
            agent::run(ui.app(), &ctx, agent::CMD_INLINE_ASSIST);
            ui.settle();
        };
        let ask = |ui: &mut Ui| {
            open(ui);
            ui.type_text("Another word");
            ui.settle();
            press(ui, "Generate");
            wait(ui, "Accept");
        };
        let close = |ui: &mut Ui| {
            ui.key(egui::Modifiers::NONE, egui::Key::Escape);
            ui.settle();
            assert!(!shows(ui, "Accept"));
        };
        // (a frame is a quarter of a second)
        let seconds = |ui: &mut Ui, n: usize| (0..4 * n).for_each(|_| ui.frame());

        ask(&mut ui);
        // the session for the next one is opened before it is asked for
        until(&mut ui, "a session ahead", || {
            count(&one, "session/new") == 2
        });
        close(&mut ui);
        // each use starts the time again
        for _ in 0..3 {
            seconds(&mut ui, 40);
            ask(&mut ui);
            close(&mut ui);
        }
        assert_eq!(
            (count(&one, "started"), count(&one, "session/prompt")),
            (1, 4)
        );

        // another one is picked, and the first one again
        open(&mut ui);
        pick(&mut ui, "First", "Second");
        until(&mut ui, "the second one", || {
            count(&two, "session/new") == 1
        });
        pick(&mut ui, "Second", "First");
        close(&mut ui);
        ask(&mut ui);
        close(&mut ui);
        assert_eq!((count(&one, "started"), count(&two, "started")), (1, 1));

        // nobody uses them
        seconds(&mut ui, 70);
        ask(&mut ui);
        close(&mut ui);
        assert_eq!((count(&one, "started"), count(&two, "started")), (2, 1));

        let page = crate::dialogs::PREFERENCE_PAGES;
        let page = page.iter().position(|p| p.0 == agent::PAGE).unwrap();
        let now = ui.h.ctx.input(|i| i.time);
        ui.app().dialogs.open_preference(page, None, now);
        ui.settle();
        assert!(shows(&ui, "Keep running for"));
        ui.shot("preferences-keep-agents");
    });
}

/// The panel is as wide as the user makes it, whatever the names of the
/// agent and its model, and the button to send stays in it.
#[cfg(unix)]
#[test]
fn the_width_is_the_users() {
    const LONG: &str = "An agent whose name is much longer than the panel has room for";
    const MODEL: &str = "A model whose name is just as long, with its version and its date";
    const AGENT: &str = r#"
say() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) say "\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}" ;;
    *'"session/new"'*) say "\"id\":$id,\"result\":{\"sessionId\":\"s$id\",\"configOptions\":[{\"id\":\"llm\",\"name\":\"Model\",\"category\":\"model\",\"type\":\"select\",\"currentValue\":\"small\",\"options\":[{\"value\":\"small\",\"name\":\"Small One\"},{\"value\":\"long\",\"name\":\"$1\"}]}]}" ;;
  esac
done
"#;
    super::isolated("agent::the_width_is_the_users", || {
        const WINDOW: f32 = 1200.0;
        let work = super::work_dir().join("app");
        std::fs::create_dir_all(&work).unwrap();
        let script = work.join("agent.sh");
        std::fs::write(&script, AGENT).unwrap();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        let agent = |name| json!({ "name": name, "command": "sh", "args": [script, MODEL] });
        let settings = json!({
            "externalAgents": [agent("Script"), agent(LONG)],
            "ollamaUrl": "http://127.0.0.1:9",
        });
        let file = crate::app::config_dir().join("agent.json");
        std::fs::write(file, settings.to_string()).unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(WINDOW, 1000.0));
        ui.app().panels.folders = vec![work];
        open_panel(&mut ui);

        // the field fills the panel, but for its margins
        let width = |ui: &Ui| {
            let seen = ui.seen();
            let field = seen
                .iter()
                .filter(|s| s.role == Role::MultilineTextInput)
                .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
                .unwrap()
                .rect;
            let send = seen
                .iter()
                .find(|s| s.role == Role::Button && s.label == "Send")
                .unwrap()
                .rect;
            assert!(
                send.left() >= field.left() && send.right() <= WINDOW && send.bottom() <= 1000.0,
                "{send:?} below {field:?}"
            );
            for s in seen.iter().filter(|s| s.role == Role::ComboBox) {
                assert!(!s.rect.shrink(1.0).intersects(send), "{s:?} over {send:?}");
            }
            WINDOW - field.left()
        };
        let mut wrong = Vec::new();
        let mut shown = "Choose a model";
        let mut edge = WINDOW - 380.0;
        for wanted in [380.0, 700.0, 300.0, 180.0] {
            // the edge follows the pointer
            let at = |x: f32| egui::pos2(x, 500.0);
            ui.hover(at(edge));
            let button = |pressed, x| egui::Event::PointerButton {
                pos: at(x),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            ui.h.event(button(true, edge));
            ui.frame();
            let to = WINDOW - wanted;
            for step in 1..=10 {
                let x = edge + (to - edge) * step as f32 / 10.0;
                ui.h.event(egui::Event::PointerMoved(at(x)));
                ui.frame();
            }
            ui.h.event(button(false, to));
            ui.settle();
            edge = to;
            let first = width(&ui);
            if (first - wanted).abs() > 12.0 {
                wrong.push(format!("{first} wide, not {wanted}"));
            }
            for (name, model) in [("Script", "Small One"), (LONG, MODEL)] {
                pick(&mut ui, shown, name);
                shown = name;
                wait(&mut ui, "Small One");
                let now = width(&ui);
                if now != first {
                    wrong.push(format!("{now} wide, not {first}, with {name}"));
                }
                if model == MODEL {
                    pick(&mut ui, "Small One", model);
                    let now = width(&ui);
                    if now != first {
                        wrong.push(format!("{now} wide, not {first}, with {model}"));
                    }
                    ui.shot(&format!("agent-width-{wanted}"));
                    pick(&mut ui, model, "Small One");
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    });
}

/// A new session of Claude Code decides by itself what needs permission; it
/// is told to ask before it gets a message, and gets none when it does not
/// listen.
#[cfg(unix)]
#[test]
fn claude_code_asks() {
    const NPX: &str = r#"#!/bin/sh
say() { printf '{"jsonrpc":"2.0",%s}\n' "$1"; }
options() { printf '"configOptions":[{"id":"mode","category":"mode","type":"select","currentValue":"%s","options":[{"value":"default","name":"Manual"},{"value":"auto","name":"Auto"}]}]' "$1"; }
n=0
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) say "\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{}}" ;;
    *'"session/new"'*) say "\"id\":$id,\"result\":{\"sessionId\":\"s1\",$(options auto)}" ;;
    *'"session/set_config_option"'*)
      echo mode >> "$LOG"
      n=$((n+1))
      if [ $n = 1 ]; then say "\"id\":$id,\"result\":{$(options auto)}"; else say "\"id\":$id,\"result\":{$(options default)}"; fi ;;
    *'"session/prompt"'*)
      echo prompt >> "$LOG"
      say "\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}" ;;
  esac
done
"#;
    super::isolated("agent::claude_code_asks", || {
        use std::os::unix::fs::PermissionsExt;
        let bin = super::work_dir().join("app");
        std::fs::create_dir_all(&bin).unwrap();
        let bin = nex_core::fs::canonicalize(&bin).unwrap();
        let (npx, log) = (bin.join("npx"), bin.join("log.txt"));
        std::fs::write(&npx, NPX).unwrap();
        std::fs::set_permissions(&npx, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        std::env::set_var("LOG", &log);
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "externalAgent": "claude-code", "ollamaUrl": "http://127.0.0.1:9" })
                .to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 1000.0));
        ui.app().panels.folders = vec![bin];
        open_panel(&mut ui);
        say_to(&mut ui, "Hello");
        wait(
            &mut ui,
            "could not be told to ask before it changes something",
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "mode\n");
        say_to(&mut ui, "Hello again");
        let started = Instant::now();
        while std::fs::read_to_string(&log).unwrap() != "mode\nmode\nprompt\n" {
            assert!(started.elapsed() < Duration::from_secs(20), "not sent");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
    });
}

/// The agent's program is in a folder that only the terminal's `PATH` has:
/// the panel says that it is not found, and tries again by itself once the
/// shell has said where it is.
#[cfg(unix)]
#[test]
fn an_agent_is_found_when_the_path_comes() {
    const OPENCODE: &str = r#"#!/bin/sh
while read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in
    *'"initialize"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"s\"}}" ;;
  esac
done
"#;
    super::isolated("agent::an_agent_is_found_when_the_path_comes", || {
        use std::os::unix::fs::PermissionsExt;
        let bin = super::work_dir().join(".opencode/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("opencode");
        std::fs::write(&program, OPENCODE).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", "/usr/bin:/bin");
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "externalAgent": "opencode", "ollamaUrl": "http://127.0.0.1:9" }).to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 1000.0));
        open_panel(&mut ui);
        pick(&mut ui, "OpenCode", "OpenCode");
        wait(
            &mut ui,
            "Cannot start opencode: it was not found in any folder of the PATH",
        );
        std::env::set_var("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        let ctx = ui.h.ctx.clone();
        agent::programs_changed(ui.app(), &ctx);
        ui.settle();
        let started = Instant::now();
        while shows(&ui, "Checking") {
            assert!(started.elapsed() < Duration::from_secs(20), "not started");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
        assert!(!shows(&ui, "cannot be used now"));
    });
}

/// Send works also when another thread's job ends while the mouse is down on
/// it, which takes the list of jobs away.
#[test]
fn a_job_that_ends_does_not_take_the_click() {
    use egui::{Event, Modifiers, PointerButton};
    super::isolated("agent::a_job_that_ends_does_not_take_the_click", || {
        let (url, released, _) = many_at_once();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "ollamaUrl": url }).to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 900.0));
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");
        say(&mut ui, "Slow job");
        press_soon(&mut ui, "✚ New Thread");
        assert!(shows(&ui, "Working"));
        ui.type_text("What now?");
        let send = |ui: &Ui| {
            let mut all = ui.seen().into_iter();
            all.find(|s| s.role == Role::Button && s.label == "Send")
                .expect("Send")
                .rect
                .center()
        };
        let pos = send(&ui);
        ui.hover(pos);
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        // (however many frames the answer takes, it is still a click)
        let ctx = ui.h.ctx.clone();
        ctx.options_mut(|o| o.input_options.max_click_duration = 1e9);
        ui.h.event(button(true));
        ui.frame();
        released.store(true, std::sync::atomic::Ordering::Relaxed);
        let started = Instant::now();
        while shows(&ui, "Working") {
            assert!(started.elapsed() < Duration::from_secs(60), "still working");
            std::thread::sleep(Duration::from_millis(5));
            ui.frame();
        }
        assert_eq!(send(&ui), pos, "the button moved");
        ui.h.event(button(false));
        ui.settle();
        // sent: it is the title of the thread now, and the field is empty
        assert!(!ui
            .seen()
            .iter()
            .any(|s| s.role == Role::MultilineTextInput && s.value == "What now?"));
        wait(&mut ui, "What?");
    });
}

/// Up shows the messages sent before, and Down goes through the lines of
/// one and on to the next, in the panel and in Inline Assist.
#[test]
fn messages_before() {
    use egui::{Key, Modifiers};
    super::isolated("agent::messages_before", || {
        let file = super::work_dir().join("a.txt");
        std::fs::write(&file, "one\ntwo\n").unwrap();
        let (url, _) = ollama(String::new(), 0);
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "ollamaUrl": url }).to_string(),
        )
        .unwrap();
        let size = egui::vec2(1200.0, 900.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        let key = |ui: &mut Ui, k: Key| {
            ui.key(Modifiers::NONE, k);
            ui.settle();
        };
        let is = |ui: &Ui, text: &str| ui.seen().iter().any(|s| s.value == text);
        #[track_caller]
        fn check(ui: &Ui, ok: bool, text: &str) {
            let seen: Vec<String> = ui.seen().into_iter().map(|s| s.value).collect();
            assert!(ok, "no {text:?} in {seen:?}");
        }
        open_panel(&mut ui);
        wait(&mut ui, "stand-in");
        // (one ends as a mention does: its list stays closed)
        for text in ["first", "second a\nsecond b", "third @a"] {
            say(&mut ui, text);
            press_soon(&mut ui, "✚ New Thread");
            // (a job that ends while Send is pressed takes the click away)
            let started = Instant::now();
            while shows(&ui, "Working") {
                assert!(started.elapsed() < Duration::from_secs(60), "still working");
                std::thread::sleep(Duration::from_millis(5));
                ui.settle();
            }
        }
        ui.type_text("draft");
        ui.settle();
        let steps = [
            (Key::ArrowUp, "third @a"),
            (Key::ArrowUp, "second a\nsecond b"),
            (Key::ArrowUp, "first"),
            (Key::ArrowUp, "first"),
            // (the caret went to the start)
            (Key::ArrowDown, "first"),
            (Key::ArrowDown, "second a\nsecond b"),
            // from its end up through its lines, and back down
            (Key::ArrowUp, "second a\nsecond b"),
            (Key::ArrowUp, "first"),
            (Key::ArrowDown, "second a\nsecond b"),
            (Key::ArrowDown, "third @a"),
            (Key::ArrowUp, "second a\nsecond b"),
            // from its first line down
            (Key::ArrowDown, "second a\nsecond b"),
            (Key::ArrowDown, "third @a"),
            (Key::ArrowDown, "draft"),
            (Key::ArrowDown, "draft"),
        ];
        for (i, (k, text)) in steps.into_iter().enumerate() {
            key(&mut ui, k);
            check(&ui, is(&ui, text), &format!("{text} at step {i}"));
        }

        let ctx = ui.h.ctx.clone();
        let open = |ui: &mut Ui| {
            ui.app().tab().doc.select(0, 3);
            agent::run(ui.app(), &ctx, agent::CMD_INLINE_ASSIST);
            ui.settle();
        };
        for prompt in ["shorter", "longer"] {
            open(&mut ui);
            ui.type_text(prompt);
            ui.settle();
            key(&mut ui, Key::Enter);
            wait(&mut ui, "Regenerate");
            key(&mut ui, Key::Escape);
        }
        open(&mut ui);
        ui.type_text("new");
        ui.settle();
        for (k, text) in [
            (Key::ArrowUp, "longer"),
            (Key::ArrowUp, "shorter"),
            (Key::ArrowDown, "longer"),
            (Key::ArrowDown, "new"),
        ] {
            key(&mut ui, k);
            check(&ui, is(&ui, text), text);
        }
    });
}

/// A keyring that is locked and never asks for its password does not stop
/// the window: the panel opens, and Ollama's models are there.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn the_window_does_not_wait_for_the_keyring() {
    super::isolated("agent::the_window_does_not_wait_for_the_keyring", || {
        use std::os::unix::fs::PermissionsExt;
        let bin = super::work_dir().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let tool = bin.join("secret-tool");
        let asked = super::work_dir().join("asked");
        let script = format!(
            "#!/bin/sh\necho \"$1\" >> '{}'\n[ \"$1\" = search ] || exec sleep 100\n",
            asked.display()
        );
        std::fs::write(&tool, script).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));

        let (url, _, _) = many_at_once();
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "ollamaUrl": url }).to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 1000.0));
        let started = Instant::now();
        open_panel(&mut ui);
        press(&mut ui, "⚙ Settings");
        ui.settle();
        wait(&mut ui, "stand-in");
        // the keys are saved apart from the window too
        let ctx = ui.h.ctx.clone();
        agent::run(ui.app(), &ctx, agent::CMD_REFRESH_MODELS);
        ui.settle();
        assert!(!agent::secrets::looked(), "the keyring did not answer yet");
        let took = started.elapsed();
        assert!(took < Duration::from_secs(20), "the window waited {took:?}");
        while !std::fs::read_to_string(&asked).is_ok_and(|t| t.contains("lookup")) {
            assert!(started.elapsed() < Duration::from_secs(20), "never asked");
            std::thread::sleep(Duration::from_millis(20));
        }
        // in the end it is given up
        while !agent::secrets::looked() {
            assert!(started.elapsed() < Duration::from_secs(60), "no time limit");
            std::thread::sleep(Duration::from_millis(100));
        }
        wait(&mut ui, "The system keyring does not answer");
    });
}

/// An agent of npx that is not in npm's cache yet is installed first, and
/// the panel says so. Then, and when it is there already, it is checked.
#[cfg(unix)]
#[test]
fn an_agent_is_installed_first() {
    // (makes the folder and its last file as npm does, each when it is told)
    const NPX: &str = r#"#!/bin/sh
dir="$npm_config_cache/_npx/$NPX_FOLDER"
mkdir -p "$dir/node_modules"
while [ ! -e "$npm_config_cache/install" ]; do sleep 0.05; done
echo '{}' > "$dir/node_modules/.package-lock.json"
while [ ! -e "$npm_config_cache/answer" ]; do sleep 0.05; done
while read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in
    *'"initialize"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"s\"}}" ;;
  esac
done
"#;
    super::isolated("agent::an_agent_is_installed_first", || {
        use std::os::unix::fs::PermissionsExt;
        let bin = super::work_dir().join(".npx/bin");
        let cache = super::work_dir().join(".npm");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        let program = bin.join("npx");
        std::fs::write(&program, NPX).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        std::env::set_var("npm_config_cache", &cache);
        // (of @zed-industries/codex-acp)
        std::env::set_var("NPX_FOLDER", "e3854e347c184741");
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(
            crate::app::config_dir().join("agent.json"),
            json!({ "externalAgent": "codex", "ollamaUrl": "http://127.0.0.1:9" }).to_string(),
        )
        .unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1200.0, 1000.0));
        open_panel(&mut ui);
        pick(&mut ui, "Codex", "Codex");
        wait(&mut ui, "Installing Codex agent…");
        assert!(!shows(&ui, "Checking"));
        std::fs::write(cache.join("install"), "").unwrap();
        wait(&mut ui, "Checking Codex…");
        assert!(!shows(&ui, "Installing"));
        std::fs::write(cache.join("answer"), "").unwrap();
        let started = Instant::now();
        while shows(&ui, "Checking") {
            assert!(started.elapsed() < Duration::from_secs(20), "not started");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
        assert!(!shows(&ui, "cannot be used now"));
    });
}
