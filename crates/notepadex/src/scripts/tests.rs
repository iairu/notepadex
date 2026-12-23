//! Scripts run for real, on a document without a window: what the app
//! answers is `docops` and a few questions.

use super::convert;
use super::docops;
use super::engine::{next, Engine, FromWorker, Job, Kind, ToWorker, Val};
use crate::macros::Step;
use egui::{Key, Modifiers};
use nex_core::{Document, Eol};
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

struct Host {
    engine: Engine,
    doc: Document,
    out: Vec<String>,
    errors: Vec<String>,
    calls: Vec<(String, Vec<Val>)>,
    handlers: Vec<String>,
    timers: usize,
    done: Vec<u64>,
}

impl Host {
    fn new(text: &str) -> Host {
        let dir = std::env::temp_dir().join("notepadex-no-scripts");
        Host::with_dir(text, dir)
    }

    fn with_dir(text: &str, dir: std::path::PathBuf) -> Host {
        let mut doc = Document::new();
        doc.eol = Eol::Unix;
        doc.insert(text);
        doc.set_caret(0, false);
        Host {
            engine: Engine::start(dir, || {}).unwrap(),
            doc,
            out: Vec::new(),
            errors: Vec::new(),
            calls: Vec::new(),
            handlers: Vec::new(),
            timers: 0,
            done: Vec::new(),
        }
    }

    fn answer(&mut self, op: String, args: Vec<Val>) -> Result<Val, String> {
        let r = docops::run(&mut self.doc, &op, args.get(1..).unwrap_or_default());
        if let Some(r) = r {
            return r;
        }
        self.calls.push((op.clone(), args));
        match op.as_str() {
            "id" => Ok(7u64.into()),
            "name" => Ok("test.txt".into()),
            "prompt" => Ok("answer".into()),
            "command" => Err("there is no command".into()),
            _ => Ok(Val::Nil),
        }
    }

    /// Answers until `n` runs have ended.
    fn serve(&mut self, n: usize) {
        let (mut ended, mut told) = (0, false);
        while ended < n || !told {
            let m = next(&self.engine.rx, Duration::from_secs(20)).expect("the script hangs");
            match m {
                FromWorker::Call { op, args } => {
                    let r = self.answer(op, args);
                    self.engine.send(ToWorker::Reply(r));
                }
                FromWorker::Print(Kind::Error, t) => self.errors.push(t),
                FromWorker::Print(_, t) => self.out.push(t),
                FromWorker::End => {
                    ended += 1;
                    told = false;
                }
                FromWorker::EventDone(id) => self.done.push(id),
                FromWorker::Handlers(names, timers) => {
                    self.handlers = names.into_iter().collect();
                    self.handlers.sort();
                    self.timers = timers;
                    told = true;
                }
                FromWorker::Begin(_) | FromWorker::EventBegin(_) => {}
            }
        }
    }

    fn start(&mut self, text: &str) {
        self.engine.send(ToWorker::Run(Job::Script {
            name: "test.lua".into(),
            text: text.into(),
            dir: None,
        }));
    }

    fn run(&mut self, text: &str) {
        self.start(text);
        self.serve(1);
    }

    fn ok(&mut self, text: &str) {
        self.run(text);
        assert_eq!(self.errors, Vec::<String>::new());
    }

    fn console(&mut self, line: &str) -> String {
        self.out.clear();
        self.engine
            .send(ToWorker::Run(Job::Console(line.to_string())));
        self.serve(1);
        self.out.join("\n")
    }
}

#[test]
fn documents_are_read_and_changed() {
    let mut h = Host::new("one\ntwö\nthree");
    h.ok(r##"
        assert(editor:line_count() == 3 and editor:line(2) == "twö")
        assert(editor:length() == 13)
        editor:set_line(2, "2")
        editor:append("\nfour")
        editor:insert_at(0, "# ")
        editor:goto_line(3, 2)
        editor:insert("X")
        assert(editor:caret() == editor:line_start(3) + 2)
        editor:delete_line(1)
        editor:delete_range(0, 1)
        print(editor:text(), #editor:lines(), editor:column_of(), editor:line_of())
    "##);
    assert_eq!(h.out, ["\ntXhree\nfour\t3\t3\t2"]);
    h.doc.eol = Eol::Windows;
    h.ok(r#"editor:set_text("a\nb") editor:set_lines(1, 2, { "x", "y", 3 })"#);
    assert_eq!(h.doc.text(), "x\r\ny\r\n3");
    h.ok("editor:change_lines(function() return {} end)");
    assert_eq!(h.doc.text(), "");
}

#[test]
fn selections_stay_on_their_text() {
    let mut h = Host::new("alpha beta gamma");
    h.ok(r#"
        editor:select(6, 10)
        editor:replace("a", "aaa")
        assert(editor:selected_text() == "betaaa", editor:selected_text())
        editor:map_selections(string.upper)
        assert(editor:selected_text() == "BETAAA")
        editor:set_selections({ { 0, 2 }, { 4, 5 } })
        local all = editor:selections()
        assert(#all == 2 and all[1][2] == 2)
        editor:map_selections(function(s) return "<" .. s .. ">" end)
        print(editor:text())
    "#);
    assert_eq!(h.out, ["<aa>al<p>haaa BETAAA gaaammaaa"]);
    assert_eq!(h.doc.selections().len(), 2);
}

#[test]
fn find_and_replace() {
    let mut h = Host::new("k1=v1\nK2=v2\nü3=v3");
    h.ok(r#"
        local a, b = editor:find("k2")
        assert(a == 6 and b == 8)
        assert(editor:find("k2", { case = true }) == nil)
        local s, e, key, value = editor:find([[(\w+)=(\w+)]], { regex = true, from = 7 })
        assert(s == 7 and key == "2" and value == "v2")
        local keys = {}
        for _, _, k in editor:matches([[^(\w+)=]], { regex = true }) do keys[#keys + 1] = k end
        assert(table.concat(keys, " ") == "k1 K2 ü3")
        assert(editor:replace([[(\w+)=(\w+)]], "$2=$1", { regex = true, to = 11 }) == 2)
        assert(editor:replace([[v(\d)]], function(all, n)
          if n ~= "2" then return all:upper() .. n + 1 end
        end, { regex = true }) == 2)
        print(editor:text())
    "#);
    assert_eq!(h.out, ["V12=k1\nv2=K2\nü3=V34"]);
    h.run("editor:find('x', { regexp = true })");
    assert!(h.errors[0].starts_with("test.lua:1: there is no option \"regexp\""));
}

#[test]
fn many_replacements_are_quick() {
    let mut h = Host::new(&"a line of text\n".repeat(20_000));
    h.doc.set_caret(16, false);
    let start = std::time::Instant::now();
    h.ok("assert(editor:replace('line', 'LINES', { case = true }) == 20000)");
    assert!(start.elapsed() < Duration::from_secs(15));
    assert_eq!(h.doc.line_text(19_999), "a LINES of text");
    assert_eq!(h.doc.line_of(h.doc.sel.caret), 1);
    h.doc.undo();
    assert_eq!(h.doc.line_text(0), "a line of text");
}

#[test]
fn whole_document_lines_leave_the_final_line_break() {
    let mut h = Host::new("bb\nccc\na\n");
    h.ok("editor:change_lines(function(l) table.sort(l) end)");
    assert_eq!(h.doc.text(), "a\nbb\nccc\n");
}

#[test]
fn map_lines_changes_deletes_and_leaves() {
    let mut h = Host::new("b\n\na\nc");
    h.ok(r#"
        editor:map_lines(function(text, n)
          if text == "" then return false end
          if text ~= "a" then return n .. text end
        end)
    "#);
    assert_eq!(h.doc.text(), "1b\na\n4c");
    // only the selected lines; the last one is not touched when the
    // selection ends at its start
    h.ok("editor:select(0, 5) editor:map_lines(function() return 'x' end)");
    assert_eq!(h.doc.text(), "x\nx\n4c");
}

#[test]
fn errors_name_the_line_of_the_script() {
    let mut h = Host::new("text");
    h.run("\n\neditor:line(9)");
    h.run("local function f() npp.command('No Such') end\nf()");
    h.run("local x = = 1");
    h.run("editor:insert({})");
    assert_eq!(
        h.errors[0],
        "test.lua:3: there is no line 9: the document has 1"
    );
    assert!(h.errors[1].starts_with("test.lua:1: there is no command"));
    assert!(h.errors[1].contains("test.lua:2:"), "{}", h.errors[1]);
    assert!(h.errors[2].starts_with("test.lua:1: "), "{}", h.errors[2]);
    assert!(h.errors[3].contains("the text must be a text"));
    // the interpreter goes on
    assert_eq!(h.console("1 + 1"), "2");
}

#[test]
fn the_console_shows_values() {
    let mut h = Host::new("text");
    assert_eq!(h.console("x = 5"), "");
    assert_eq!(h.console("x, 'a', nil"), "5\ta\tnil");
    assert_eq!(h.console("{1, 'b', k = {true}}"), r#"{1, "b", k = {true}}"#);
    assert_eq!(h.console("=editor"), "document(test.txt)");
    assert_eq!(h.console("for i = 1, 2 do io.write(i, '\\n') end"), "1\n2");
    assert_eq!(h.console("npp.prompt('?')"), "answer");
    // os.exit ends the script only
    h.out.clear();
    h.ok("print(1) os.exit() print(2)");
    assert_eq!(h.out, ["1"]);
}

#[test]
fn a_script_can_be_stopped() {
    let mut h = Host::new("");
    // also one that catches its errors
    for script in [
        "while true do end",
        "while true do pcall(function() while true do end end) end",
    ] {
        h.start(script);
        std::thread::sleep(Duration::from_millis(50));
        h.engine.shared.stop.store(true, SeqCst);
        h.serve(1);
    }
    h.start("npp.sleep(60000)");
    std::thread::sleep(Duration::from_millis(50));
    h.engine.shared.stop.store(true, SeqCst);
    h.serve(1);
    assert_eq!(h.errors.len(), 3);
    assert!(
        h.errors.iter().all(|e| e.contains("stopped")),
        "{:?}",
        h.errors
    );
    assert_eq!(h.console("'alive'"), "alive");
}

#[test]
fn memory_is_limited() {
    let mut h = Host::new("");
    h.run("local t = {} for i = 1, 100 do t[i] = string.rep('x', 1 << 26) .. i end");
    assert!(h.errors[0].contains("memory"), "{}", h.errors[0]);
    assert_eq!(h.console("'alive'"), "alive");
}

#[test]
fn events_and_timers() {
    let mut h = Host::new("text");
    let script = r#"
        npp.on("save", function(doc) print("saved", doc:id()) end)
        npp.on("beforesave", function(doc) doc:append("!") end)
        npp.after(20, function() print("later") end)
    "#;
    h.ok(script);
    // running it again replaces its handlers
    h.ok(script);
    assert_eq!(h.handlers, ["beforesave", "save"]);
    assert_eq!(h.timers, 1);
    h.serve(1);
    assert_eq!(h.out, ["later"]);
    assert_eq!(h.timers, 0);
    h.engine.send(ToWorker::Event {
        name: "save",
        args: vec![3u64.into()],
        sync: None,
    });
    h.serve(1);
    assert_eq!(h.out[1..], ["saved\t7"]);
    h.engine.send(ToWorker::Event {
        name: "beforesave",
        args: vec![3u64.into()],
        sync: Some(1),
    });
    h.serve(1);
    while h.done.is_empty() {
        if let Some(FromWorker::EventDone(id)) = next(&h.engine.rx, Duration::from_secs(5)) {
            h.done.push(id);
        }
    }
    assert_eq!(h.doc.text(), "text!");
    // a handler that fails is taken away
    h.ok("npp.on('change', function() error('oops') end)");
    h.engine.send(ToWorker::Event {
        name: "change",
        args: vec![3u64.into()],
        sync: None,
    });
    h.serve(1);
    assert!(h.errors[0].contains("oops") && h.errors[1].contains("removed"));
    // test.lua ran again without the others
    assert_eq!(h.handlers, Vec::<String>::new());
    h.run("npp.on('saved', print)");
    assert!(h.errors[2].contains("there is no event \"saved\""));
}

#[test]
fn an_event_is_handled_while_a_script_waits() {
    let mut h = Host::new("text");
    h.ok("npp.on('beforesave', function(doc) doc:set_text('changed') end)");
    // a script that sleeps, and a save meanwhile
    h.engine
        .send(ToWorker::Run(Job::Console("npp.sleep(300)".into())));
    std::thread::sleep(Duration::from_millis(50));
    h.engine.send(ToWorker::Event {
        name: "beforesave",
        args: vec![3u64.into()],
        sync: Some(1),
    });
    h.serve(2);
    assert_eq!(h.done, [1]);
    assert_eq!(h.doc.text(), "changed");
}

#[test]
fn modules_are_found_and_read_again() {
    let dir = std::env::temp_dir().join(format!("nex-scripts-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    std::fs::write(dir.join("lib/mine.lua"), "return { n = 1 }").unwrap();
    let mut h = Host::with_dir("", dir.clone());
    h.ok("print(require('mine').n)");
    std::fs::write(dir.join("lib/mine.lua"), "return { n = 2 }").unwrap();
    h.ok("print(require('mine').n)");
    assert_eq!(h.out, ["1", "2"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn until_the_end_of_the_document() {
    let mut h = Host::new("a\nb\nc\n");
    h.ok(r#"
        npp.until_end(function()
          editor:insert("- ")
          editor:goto_pos(editor:line_end())
          editor:goto_pos(editor:caret() + 1)
        end)
    "#);
    assert_eq!(h.doc.text(), "- a\n- b\n- c\n");
}

#[test]
fn the_examples_run() {
    let mut h = Host::new("ccc\na\nbb");
    h.ok(include_str!("examples/sort_by_length.lua"));
    assert_eq!(h.doc.text(), "a\nbb\nccc");
    h.ok(include_str!("examples/count_words.lua"));
    assert_eq!(h.out[0], "test.txt: 3 different words");
    let mut h = Host::new("// Last modified: long ago\n");
    h.ok(include_str!("examples/last_modified.lua"));
    h.engine.send(ToWorker::Event {
        name: "beforesave",
        args: vec![3u64.into()],
        sync: None,
    });
    h.serve(1);
    assert!(h.doc.text().starts_with("// Last modified: 20"));
}

#[test]
fn a_macro_becomes_a_script_that_runs() {
    let mut search = crate::find_macro::FindStep::new(crate::find_macro::Button::ReplaceAll);
    search.find = "a\"b".into();
    search.replace = "c".into();
    search.set_option("case", true);
    let steps = [
        Step::Text("say \"hi\"\u{1}2".into()),
        Step::Key(Key::ArrowRight, Modifiers::CTRL | Modifiers::SHIFT),
        Step::Key(Key::ArrowDown, Modifiers::NONE),
        Step::Key(Key::ArrowDown, Modifiers::NONE),
        Step::Key(Key::ArrowDown, Modifiers::NONE),
        Step::Paste("a\r\n\tb\\".into()),
        Step::Command(crate::resources::cmd::IDM_EDIT_PASTE),
        Step::Command(42016),
        Step::Cut,
        Step::Find(search),
    ];
    let text = convert::script("My macro", &steps, &|id| {
        (format!("IDM_{id}"), "Edit > Case".into())
    });
    assert!(text.starts_with("-- My macro: converted"));
    for line in [
        r#"  editor:type("say \"hi\"\0012")"#,
        r#"  editor:key("Ctrl+Shift+Right")"#,
        "  for _ = 1, 3 do\n    editor:key(\"Down\")\n  end",
        r#"  editor:insert("a\r\n\tb\\")"#,
        "  editor:insert(npp.clipboard())",
        r#"  npp.command("IDM_42016") -- Edit > Case"#,
        "  editor:cut()",
        r#"  npp.search("replace_all", { find = "a\"b", replace = "c", case = true })"#,
    ] {
        assert!(text.contains(line), "{line}\nis not in\n{text}");
    }
    let mut h = Host::new("");
    // the fake app has no commands
    h.run(
        &text
            .replace("npp.command", "npp.status")
            .replace("npp.search", "npp.status")
            .replace("npp.clipboard()", "''"),
    );
    assert_eq!(h.errors, Vec::<String>::new());
    let ops: Vec<&str> = h.calls.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(
        ops,
        ["type", "key", "key", "key", "key", "status", "cut", "status"]
    );
}

/// The examples of the website's page.
#[test]
fn documented_replacements() {
    let mut h = Host::new("a  \nb\t\nc");
    h.ok(r#"editor:replace("[ \\t]+$", "", { regex = true })"#);
    assert_eq!(h.doc.text(), "a\nb\nc");
    let mut h = Host::new("$10 and $25");
    h.ok(r#"
        editor:replace([[\$(\d+)]], function(all, price)
          return "$" .. math.floor(price * 1.1 + 0.5)
        end, { regex = true })
    "#);
    assert_eq!(h.doc.text(), "$11 and $28");
}
