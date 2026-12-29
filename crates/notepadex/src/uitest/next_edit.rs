//! Edit > AI Completion > Predict the Next Edit, with a stand-in for the
//! user's Ollama.

use super::driver::Ui;
use super::{isolated, work_dir};
use egui::{Key, Modifiers};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Asked = Arc<Mutex<Vec<Value>>>;

/// A server whose model writes the excerpt again with `from` replaced by
/// `to`, and has no completions.
fn ollama(from: &'static str, to: &'static str) -> (String, Asked) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Asked::default();
    let log = asked.clone();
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
            let answer = if first.contains("/api/show") {
                json!({ "capabilities": ["completion", "insert"] })
            } else if first.contains("/api/generate") {
                let v: Value = serde_json::from_slice(&body).unwrap();
                let prompt = v["prompt"].as_str().unwrap().to_string();
                log.lock().unwrap().push(v.clone());
                if v["raw"] == true {
                    json!({ "response": zeta(&prompt, from, to) })
                } else if v["suffix"].is_string() {
                    json!({ "response": "" })
                } else {
                    let excerpt = prompt.rsplit("```\n").nth(1).unwrap();
                    json!({ "response": format!("```\n{}```", excerpt.replace(from, to)) })
                }
            } else {
                json!({ "models": [{ "name": "stand-in" }] })
            };
            let text = answer.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (url, asked)
}

/// Zed's model: writes the marked region again, with `from` replaced by
/// `to`.
fn zeta(prompt: &str, from: &str, to: &str) -> String {
    let own = prompt.rsplit("<filename>").next().unwrap();
    let (region, end) = match own.split_once("<<<<<<< CURRENT\n") {
        Some((_, r)) => (r.split_once("=======\n").unwrap().0, ">>>>>>> UPDATED\n"),
        None => {
            let at = own.find("<|marker_1|>").unwrap();
            (&own[at..own.rfind("|>").unwrap() + 2], "")
        }
    };
    region.replace("<|user_cursor|>", "").replace(from, to) + end
}

fn open(url: &str, model: &str, dark: bool, files: &[(&str, &str)]) -> Ui {
    let paths: Vec<_> = files
        .iter()
        .map(|(name, text)| {
            let p = work_dir().join(name);
            std::fs::write(&p, text).unwrap();
            p
        })
        .collect();
    let mut ui = Ui::sized(dark, &paths, egui::vec2(1100.0, 640.0));
    ui.app().ai_complete.settings = crate::ai_complete::Settings {
        enabled: true,
        url: url.into(),
        model: model.into(),
        ..Default::default()
    };
    ui.app().tab().view.focus = true;
    ui.settle();
    ui
}

/// Selects the first `old` and types `new` over it.
fn retype(ui: &mut Ui, old: &str, new: &str) {
    let text = ui.text();
    let at = text[..text.find(old).unwrap()].chars().count();
    let doc = ui.app().doc();
    doc.set_caret(at, false);
    doc.set_caret(at + old.chars().count(), true);
    ui.frame();
    ui.type_text(new);
}

/// Frames until an edit is offered.
fn offered(ui: &mut Ui, wait: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(wait);
    while Instant::now() < end {
        ui.frame();
        if ui.app().tab().view.next_edit.is_some() {
            ui.frame();
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn tab(ui: &mut Ui) {
    ui.key(Modifiers::NONE, Key::Tab);
    ui.settle();
}

fn code() -> String {
    let filler: String = (0..60).map(|i| format!("# line {i}\n")).collect();
    format!("count = 0\nfor x in range(3):\n    count += x\n{filler}print(count)\n")
}

#[test]
fn tab_goes_to_the_next_edit_and_makes_it() {
    isolated("next_edit::tab_goes_to_the_next_edit_and_makes_it", || {
        let (url, asked) = ollama("count", "total");
        let mut ui = open(&url, "stand-in", false, &[("sum.py", &code())]);
        retype(&mut ui, "count", "total");
        assert!(offered(&mut ui, 20), "nothing offered");
        ui.shot("next-edit-offered");
        let prompt = asked.lock().unwrap().last().unwrap()["prompt"].to_string();
        assert!(prompt.contains("-count = 0") && prompt.contains("+total = 0"));
        // it is on another line: there first
        tab(&mut ui);
        assert!(ui.text().contains("    count += x"));
        let caret = ui.app().doc().sel.caret;
        assert_eq!(ui.app().doc().line_of(caret), 2);
        ui.shot("next-edit-at-the-caret");
        tab(&mut ui);
        assert!(ui.text().contains("    total += x"));
        // then the one at the end of the file, out of sight
        assert!(ui.text().contains("print(count)"));
        assert!(offered(&mut ui, 20), "no edit further down");
        ui.shot("next-edit-out-of-sight");
        tab(&mut ui);
        tab(&mut ui);
        assert!(ui.text().ends_with("print(total)\n"));
        // one undo step each
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_EDIT_UNDO);
        assert!(ui.text().ends_with("print(count)\n"));
        assert!(ui.text().contains("    total += x"));
    });
}

#[test]
fn esc_and_typing_drop_it_and_tab_is_a_tab_again() {
    isolated(
        "next_edit::esc_and_typing_drop_it_and_tab_is_a_tab_again",
        || {
            let (url, _) = ollama("count", "total");
            let mut ui = open(&url, "stand-in", true, &[("sum.py", &code())]);
            retype(&mut ui, "count", "total");
            assert!(offered(&mut ui, 20));
            ui.shot("next-edit-dark");
            ui.key(Modifiers::NONE, Key::Escape);
            assert!(ui.app().tab().view.next_edit.is_none());
            let before = ui.text();
            ui.key(Modifiers::NONE, Key::Tab);
            assert_ne!(ui.text(), before);
            assert!(ui.text().contains("count += x"));
            // turned off in the settings: nothing more
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, crate::ai_complete::CMD_SETTINGS);
            ui.settle();
            ui.shot("next-edit-settings");
            let label = "Predict the next edit, also elsewhere in the file";
            let at = ui.seen().into_iter().find(|s| s.label == label).unwrap();
            ui.click_at(at.rect.center());
            ui.settle();
            assert!(!ui.app().ai_complete.settings.predict);
            ui.app().ai_complete.window = false;
            ui.app().tab().view.focus = true;
            ui.settle();
            retype(&mut ui, "range", "rang");
            assert!(!offered(&mut ui, 2));
        },
    );
}

/// The list of words that opens while typing has the Tab key; the edit is
/// offered when it closes, also by moving away. With a language server the
/// list comes a moment later, maybe after the edit.
#[test]
fn a_list_of_words_goes_first() {
    isolated("next_edit::a_list_of_words_goes_first", || {
        let (url, _) = ollama("count", "total");
        let text = "def total_price(items):\n    count = 0\n    count += 1\n";
        let shown = |ui: &mut Ui| {
            let t = ui.app().tab();
            (t.view.next_edit.as_ref()).is_some_and(|n| n.live(&t.doc, &t.view))
        };
        for key in [Key::Escape, Key::ArrowRight] {
            let mut ui = open(&url, "stand-in", false, &[("sum.py", text)]);
            retype(&mut ui, "count", "total");
            let end = Instant::now() + Duration::from_secs(20);
            while ui.app().tab().view.lsp.completion.is_none() {
                assert!(Instant::now() < end, "no list of words");
                ui.frame();
                std::thread::sleep(Duration::from_millis(10));
            }
            for _ in 0..50 {
                ui.frame();
                assert!(!shown(&mut ui));
                std::thread::sleep(Duration::from_millis(10));
            }
            ui.key(Modifiers::NONE, key);
            assert!(offered(&mut ui, 20) && shown(&mut ui), "{key:?}");
        }
    });
}

#[test]
fn an_edit_in_one_file_leads_to_another() {
    isolated("next_edit::an_edit_in_one_file_leads_to_another", || {
        let (url, asked) = ollama("area(2, 3)", "area(2, 3, 1)");
        let files = [
            ("use.py", "from shapes import area\nprint(area(2, 3))\n"),
            ("shapes.py", "def area(w, h):\n    return w * h\n"),
            (".env", "KEY=area_of_secrets\n"),
        ];
        let mut ui = open(&url, "stand-in", false, &files);
        let to = |ui: &mut Ui, i: usize| {
            ui.app().active = i;
            ui.app().tab().view.focus = true;
            ui.settle();
        };
        to(&mut ui, 1);
        retype(&mut ui, "w, h", "w, h, scale");
        ui.settle();
        to(&mut ui, 0);
        assert!(offered(&mut ui, 20), "nothing offered");
        tab(&mut ui);
        tab(&mut ui);
        assert!(ui.text().contains("print(area(2, 3, 1))"));
        let asked = asked.lock().unwrap();
        let prompt = asked
            .iter()
            .filter_map(|v| v["prompt"].as_str())
            .find(|p| p.contains("The excerpt of use.py"))
            .unwrap();
        assert!(
            prompt.contains("The change so far, in shapes.py:"),
            "{prompt}"
        );
        assert!(prompt.contains("From shapes.py, for reference:"));
        assert!(!prompt.contains("area_of_secrets"));
    });
}

#[test]
fn zeds_model_predicts_at_the_caret_and_elsewhere() {
    isolated(
        "next_edit::zeds_model_predicts_at_the_caret_and_elsewhere",
        || {
            for model in ["zeta2", "hf.co/someone/zeta-2.1-GGUF:Q4_K_M"] {
                let (url, asked) = ollama("count", "total");
                let mut ui = open(&url, model, false, &[("sum.py", &code())]);
                retype(&mut ui, "count", "total");
                assert!(offered(&mut ui, 20), "nothing offered by {model}");
                {
                    let asked = asked.lock().unwrap();
                    let last = asked.last().unwrap();
                    let prompt = last["prompt"].as_str().unwrap();
                    assert!(prompt.starts_with("<[fim-suffix]>"), "{prompt}");
                    assert!(prompt.contains("-count = 0\n+total = 0\n"));
                    assert!(last.get("suffix").is_none() && last.get("system").is_none());
                }
                // all of them, one after the other: also the last line,
                // which is far from the caret
                let end = Instant::now() + Duration::from_secs(40);
                while ui.text().contains("count") {
                    assert!(Instant::now() < end, "{}", ui.text());
                    if offered(&mut ui, 1) {
                        tab(&mut ui);
                    }
                }
                assert!(ui.text().contains("    total += x"));
                assert!(ui.text().ends_with("print(total)\n"));
            }
            // the settings say what it is
            let (url, _) = ollama("count", "total");
            let mut ui = open(&url, "zeta-2.1", true, &[("sum.py", &code())]);
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, crate::ai_complete::CMD_SETTINGS);
            ui.settle();
            ui.shot("next-edit-zeta-settings");
        },
    );
}

#[test]
fn zeds_model_completes_and_gets_no_secrets() {
    isolated(
        "next_edit::zeds_model_completes_and_gets_no_secrets",
        || {
            let (url, asked) = ollama("x = su", "x = sum(y)");
            let key = &format!("ghp_FAKESECRET{}", "a1B2c3D4e5F6G".repeat(2));
            let text = format!("token = \"{key}\"\ny = [1]\nx = s\nprint(x)\n");
            let mut ui = open(&url, "zeta-2.1", false, &[("a.py", &text)]);
            // completions alone
            ui.app().ai_complete.settings.predict = false;
            retype(&mut ui, "x = s", "x = su");
            let end = Instant::now() + Duration::from_secs(20);
            let shown = |ui: &mut Ui| {
                let t = ui.app().tab();
                (t.view.ghost.as_ref()).is_some_and(|g| g.live(&t.doc, &t.view))
            };
            let mut open_for = 0;
            while !shown(&mut ui) {
                let v = &ui.app().tab().view;
                let list = v.lsp.completion.is_some() || v.popups.list.is_some();
                assert!(Instant::now() < end, "nothing offered; a list: {list}");
                open_for = if list { open_for + 1 } else { 0 };
                if open_for > 20 {
                    // it goes first, and the completion after it. (An Esc for
                    // a list that is closing by itself would drop that)
                    ui.key(Modifiers::NONE, Key::Escape);
                }
                ui.frame();
                std::thread::sleep(Duration::from_millis(10));
            }
            let ghost = ui.app().tab().view.ghost.clone().unwrap();
            assert_eq!(ghost.text, "m(y)");
            tab(&mut ui);
            assert!(ui.text().contains("x = sum(y)\nprint(x)") && ui.text().contains(key));
            let asked = asked.lock().unwrap();
            assert!(!asked.is_empty() && !asked.iter().any(|v| v.to_string().contains(key)));
        },
    );
}

/// By hand, with a real Ollama: `NEX_OLLAMA_MODEL=qwen2.5-coder:3b cargo
/// test -p notepadex next_edit -- --ignored --nocapture`.
#[test]
#[ignore = "needs Ollama and a model"]
fn with_a_real_model() {
    isolated("next_edit::with_a_real_model", || {
        let model = std::env::var("NEX_OLLAMA_MODEL").unwrap_or("qwen2.5-coder:3b".into());
        let rust = "struct Cart {\n    items: Vec<Item>,\n}\n\nfn total_price(cart: &Cart) -> f64 {\n    let mut count = 0.0;\n    for item in &cart.items {\n        count += item.price;\n    }\n    count\n}\n";
        let mut ui = open(
            "http://127.0.0.1:11434",
            &model,
            false,
            &[("cart.rs", rust)],
        );
        retype(&mut ui, "count", "total");
        // closes the list of words
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(
            offered(&mut ui, 90),
            "nothing offered: {:?}",
            ui.app().ai_complete.error
        );
        ui.shot("next-edit-real-model");
        for _ in 0..4 {
            tab(&mut ui);
        }
        println!("{}", ui.text());
        assert!(ui.text().contains("total += item.price;") && ui.text().contains("    total\n"));
    });
}

/// An Ollama that has no model until it is told to fetch one, which is
/// made of the file `sha`. Gives the requests' paths.
fn empty_ollama(sha: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    std::thread::spawn(move || {
        let mut there = false;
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
            let path = first.split(' ').nth(1).unwrap().to_string();
            let mut status = "200 OK";
            let text = match path.as_str() {
                "/api/pull" => {
                    there = true;
                    "{\"status\":\"pulling\",\"total\":5000000000,\"completed\":2500000000}\n{\"status\":\"success\"}\n".to_string()
                }
                "/api/delete" => {
                    there = false;
                    String::new()
                }
                "/api/show" if there => {
                    json!({ "modelfile": format!("FROM /blobs/sha256-{sha}\n") }).to_string()
                }
                "/api/tags" => json!({ "models": [] }).to_string(),
                _ => {
                    status = "404 Not Found";
                    json!({ "error": "model not found" }).to_string()
                }
            };
            log.lock().unwrap().push(path);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (url, seen)
}

/// Clicks `label` once it is there.
fn click(ui: &mut Ui, label: &str) {
    let at = wait_for(ui, label);
    ui.click_at(at);
    ui.frame();
}

fn wait_for(ui: &mut Ui, label: &str) -> egui::Pos2 {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        ui.frame();
        if let Some(s) = ui.seen().into_iter().find(|s| s.label == label) {
            return s.rect.center();
        }
        let seen = || ui.seen().into_iter().map(|s| s.label).collect::<Vec<_>>();
        assert!(Instant::now() < end, "no {label:?} in {:?}", seen());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn zeta_is_fetched_only_when_asked_for() {
    isolated("next_edit::zeta_is_fetched_only_when_asked_for", || {
        let right = "f031e71d3a467f23457964f7168b9158189a91231efc28cc8b91e6ea473dd71b";
        for (sha, dark) in [(right, false), ("0000", true)] {
            let (url, seen) = empty_ollama(sha);
            let mut ui = open(&url, "", dark, &[("sum.py", &code())]);
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, crate::ai_complete::CMD_SETTINGS);
            ui.settle();
            assert!(!ui.seen().iter().any(|s| s.label == "Download"));
            click(&mut ui, "Zed's Zeta");
            wait_for(&mut ui, "Download");
            ui.shot("zeta-download");
            let pulled = |seen: &Mutex<Vec<String>>| {
                let seen = seen.lock().unwrap();
                seen.iter().any(|p| p == "/api/pull")
            };
            assert!(!pulled(&seen), "fetched before it was asked for");
            click(&mut ui, "Download");
            if sha == right {
                wait_for(&mut ui, "Delete");
                ui.shot("zeta-ready");
                assert!(ui.app().ai_complete.error.is_none());
                click(&mut ui, "Delete");
                wait_for(&mut ui, "Download");
            } else {
                // another file: deleted, and said so
                let end = Instant::now() + Duration::from_secs(20);
                while ui.app().ai_complete.error.is_none() {
                    assert!(Instant::now() < end);
                    ui.frame();
                    std::thread::sleep(Duration::from_millis(10));
                }
                wait_for(&mut ui, "Download");
                ui.shot("zeta-another-file");
                assert!(seen.lock().unwrap().iter().any(|p| p == "/api/delete"));
            }
            assert!(pulled(&seen));
        }
    });
}
