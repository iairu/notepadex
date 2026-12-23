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
