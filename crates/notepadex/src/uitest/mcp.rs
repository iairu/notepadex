//! The MCP server as an assistant uses it: every tool, by requests to the
//! running server, and what it did to the documents and files.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

struct Client {
    port: u16,
    key: String,
}

impl Client {
    /// Sends a request, and lets the window go on until the answer is there.
    fn ask(&self, ui: &mut Ui, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let body = body.to_string();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\n\
             Content-Type: application/json\r\nConnection: close\r\n\
             Content-Length: {}\r\n\r\n{body}",
            self.port,
            self.key,
            body.len()
        );
        let port = self.port;
        let answer = std::thread::spawn(move || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            s.write_all(request.as_bytes()).unwrap();
            let mut text = String::new();
            s.read_to_string(&mut text).unwrap();
            text
        });
        let end = Instant::now() + Duration::from_secs(20);
        while !answer.is_finished() {
            assert!(Instant::now() < end, "no answer to {method}");
            ui.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        ui.settle();
        let text = answer.join().unwrap();
        let (_, body) = text.split_once("\r\n\r\n").expect("a body");
        serde_json::from_str::<Value>(body).expect(body)["result"].clone()
    }

    /// Calls a tool: what it says, as an error when it refused.
    fn call(&self, ui: &mut Ui, tool: &str, args: Value) -> Result<String, String> {
        let params = json!({"name": tool, "arguments": args});
        let r = self.ask(ui, "tools/call", params);
        let text = r["content"][0]["text"].as_str().unwrap_or("no text");
        match r["isError"].as_bool() {
            Some(true) => Err(text.to_string()),
            _ => Ok(text.to_string()),
        }
    }
}

fn set(ui: &mut Ui, id: &str, on: bool) {
    let page = ui.app().dialogs.preference_page_mut(crate::mcp::PAGE);
    page.set_checked(id, on);
    ui.settle();
}

#[test]
fn every_tool_through_the_server() {
    isolated("mcp::every_tool_through_the_server", || {
        let dir = nex_core::fs::canonicalize(&work_dir()).unwrap();
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        std::fs::write(&first, "one\ntwo\nthree\n").unwrap();
        std::fs::write(&second, "another one\n").unwrap();
        let mut ui = Ui::sized(false, &[first.clone()], egui::vec2(1000.0, 700.0));
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let page = ui.app().dialogs.preference_page_mut(crate::mcp::PAGE);
        page.set_text("IDC_MCP_PORT_EDIT", port.to_string());
        set(&mut ui, "IDC_CHECK_MCP_ALLOWEDIT", false);
        set(&mut ui, "IDC_CHECK_MCP_ENABLE", true);
        let ctx = ui.h.ctx.clone();
        let key = crate::mcp::key_for_setup(ui.app(), &ctx).expect("a key");
        let client = Client { port, key };

        let listed = client.ask(&mut ui, "tools/list", json!({}));
        let listed = listed["tools"].as_array().expect("tools").clone();
        let mut names: Vec<String> = listed
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        let mut problems = Problems::default();
        for t in &listed {
            for hint in [
                "readOnlyHint",
                "destructiveHint",
                "idempotentHint",
                "openWorldHint",
            ] {
                problems.check(t["annotations"][hint].is_boolean(), || {
                    format!("{}: no {hint}", t["name"])
                });
            }
        }

        // without the leave to change documents
        let refused = client.call(&mut ui, "insert_text", json!({"text": "x"}));
        problems.check(refused.is_err(), || format!("not refused: {refused:?}"));
        assert_eq!(ui.text(), "one\ntwo\nthree\n");
        set(&mut ui, "IDC_CHECK_MCP_ALLOWEDIT", true);

        // each tool, what its answer has in it, and the text of the document
        // in front afterwards
        let new = dir.join("new.txt");
        let steps = [
            (
                "list_documents",
                json!({}),
                "first.txt",
                "one\ntwo\nthree\n",
            ),
            (
                "read_document",
                json!({"start_line": 2, "end_line": 2}),
                "two",
                "one\ntwo\nthree\n",
            ),
            (
                "select_range",
                json!({"start_line": 2, "end_line": 2}),
                "\"two\"",
                "one\ntwo\nthree\n",
            ),
            ("get_selection", json!({}), "\"two\"", "one\ntwo\nthree\n"),
            (
                "replace_selection",
                json!({"text": "2"}),
                "Replaced",
                "one\n2\nthree\n",
            ),
            (
                "replace_text",
                json!({"old_text": "three", "new_text": "3"}),
                "line 3",
                "one\n2\n3\n",
            ),
            (
                "insert_text",
                json!({"text": "0\n", "line": 1}),
                "line 1",
                "0\none\n2\n3\n",
            ),
            (
                "search",
                json!({"query": "ONE"}),
                "first.txt",
                "0\none\n2\n3\n",
            ),
            (
                "set_document_text",
                json!({"text": "all new"}),
                "1 lines",
                "all new",
            ),
            (
                "list_commands",
                json!({"filter": "UPPERCASE"}),
                "IDM_EDIT_UPPERCASE",
                "all new",
            ),
            (
                "run_command",
                json!({"command": "IDM_EDIT_SELECTALL"}),
                "Ran IDM_EDIT_SELECTALL",
                "all new",
            ),
            ("save_document", json!({}), "Saved", "all new"),
            (
                "open_file",
                json!({"path": second}),
                "second.txt",
                "another one\n",
            ),
            (
                "activate_document",
                json!({"document": "first.txt"}),
                "first.txt",
                "all new",
            ),
            (
                "close_document",
                json!({"document": "first.txt"}),
                "Closed",
                "another one\n",
            ),
            (
                "create_file",
                json!({"path": new, "text": "made\n"}),
                "new.txt",
                "made\n",
            ),
            ("new_document", json!({}), "", ""),
        ];
        for (tool, args, says, text) in steps {
            let answer = client.call(&mut ui, tool, args);
            let fits = answer.as_ref().is_ok_and(|a| a.contains(says));
            problems.check(fits, || format!("{tool} says {answer:?}"));
            let now = ui.text();
            problems.check(now == text, || format!("after {tool}: {now:?}"));
            names.retain(|n| n != tool);
        }
        problems.check(names.is_empty(), || format!("not tried: {names:?}"));
        let on_disk = |path| std::fs::read_to_string(path).unwrap_or_default();
        problems.check(on_disk(&first) == "all new", || "not saved".into());
        problems.check(on_disk(&new) == "made\n", || "not created".into());
        problems.finish();
    });
}
