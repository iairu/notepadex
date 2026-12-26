//! Language servers nobody uses rest, and start when somebody returns
//! (`crate::lsp`, `nex_lsp::Command::InUse`).

use super::driver::Ui;
use egui::vec2;
use std::time::{Duration, Instant};

/// A server that finds each "ERR", and notes when it starts and ends.
const SERVER: &str = r#"
import json, sys
# (no \r\n on Windows)
log = open(sys.argv[1], 'a', newline='\n')
def note(what):
    log.write(what + '\n')
    log.flush()
def send(v):
    body = json.dumps(dict(v, jsonrpc='2.0')).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n' % len(body) + body)
    sys.stdout.buffer.flush()
def check(uri, text):
    found = []
    for n, line in enumerate(text.split('\n')):
        at = line.find('ERR')
        if at >= 0:
            found.append({'range': {'start': {'line': n, 'character': at}, 'end': {'line': n, 'character': at + 3}},
                          'severity': 1, 'message': 'found ERR'})
    send({'method': 'textDocument/publishDiagnostics', 'params': {'uri': uri, 'diagnostics': found}})
note('start')
while True:
    size = 0
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            sys.exit()
        if not line.strip():
            break
        if line.lower().startswith(b'content-length:'):
            size = int(line.split(b':')[1])
    m = json.loads(sys.stdin.buffer.read(size))
    method, p = m.get('method'), m.get('params')
    if method == 'initialize':
        send({'id': m['id'], 'result': {'capabilities': {'textDocumentSync': 1}}})
    elif method == 'textDocument/didOpen':
        check(p['textDocument']['uri'], p['textDocument']['text'])
    elif method == 'textDocument/didChange':
        check(p['textDocument']['uri'], p['contentChanges'][0]['text'])
    elif method == 'shutdown':
        note('end')
        send({'id': m['id'], 'result': None})
    elif method == 'exit':
        sys.exit()
    elif method and 'id' in m:
        send({'id': m['id'], 'result': None})
"#;

fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        let state = crate::lsp::status_text(ui.app());
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "no {what}: {state}"
        );
        std::thread::sleep(Duration::from_millis(20));
        ui.frame();
    }
}

fn says(what: &'static str) -> impl Fn(&mut Ui) -> bool {
    move |ui| crate::lsp::status_text(ui.app()).contains(what)
}

fn marks(ui: &mut Ui) -> usize {
    let i = ui.app().active;
    ui.app().tabs[i].view.lsp.squiggles.len()
}

#[test]
fn a_server_rests_while_nobody_is_there() {
    super::isolated("resting::a_server_rests_while_nobody_is_there", || {
        let python = if cfg!(windows) { "python" } else { "python3" };
        let there = std::process::Command::new(python).arg("-V").output();
        if !there.is_ok_and(|o| o.status.success()) {
            eprintln!("not tried: no Python");
            return;
        }
        let dir = super::work_dir();
        let (script, log) = (dir.join("server.py"), dir.join("log.txt"));
        std::fs::write(&script, SERVER).unwrap();
        let config = crate::lsp::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let json = serde_json::json!({
            "auto_install": false,
            "rest_after": 0.05,
            "servers": {"small": {"command": python, "args": [script, log], "languages": ["tcl"]}},
        });
        std::fs::write(config.join("lsp.json"), json.to_string()).unwrap();
        let file = dir.join("a.tcl");
        std::fs::write(&file, "one\nERR\n").unwrap();
        let notes = || std::fs::read_to_string(&log).unwrap_or_default();

        let mut ui = Ui::sized(false, &[file], vec2(1000.0, 700.0));
        until(&mut ui, "error", |ui| marks(ui) == 1);
        // nobody touches anything
        until(&mut ui, "rest", says("small: resting"));
        until(&mut ui, "end", |_| notes() == "start\nend\n");
        assert_eq!(marks(&mut ui), 1, "the error stays");
        assert!(says("\u{2716} 1")(&mut ui));
        ui.shot("server-resting");

        // somebody types
        ui.app().tabs[0].view.focus = true;
        ui.frame();
        ui.type_text("ERR ");
        until(&mut ui, "errors of now", |ui| {
            marks(ui) == 2 && !says("resting")(ui)
        });
        assert_eq!(notes(), "start\nend\nstart\n");
    });
}
