//! JSON-RPC 2.0 over a program's standard input and output, one message
//! per line: how both the Agent Client Protocol ([`super::acp`]) and MCP's
//! stdio transport ([`super::context_servers`]) talk to their programs.
//!
//! A reader thread hands what the program sends to [`Peer::rx`] and wakes
//! the window; nothing here blocks the window.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

/// An error a request was answered with.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// What the program sent.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// The answer to one of our requests, by its id.
    Response {
        id: u64,
        result: Result<Value, RpcError>,
    },
    /// The program asks something of us; answer with [`Peer::respond`].
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// The program ended or closed its output (with why, if it said).
    Closed(String),
}

/// Reads one line of the program's output.
pub fn parse(line: &str) -> Option<Incoming> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let method = v.get("method").and_then(Value::as_str);
    let id = v.get("id").filter(|i| !i.is_null());
    match (method, id) {
        (Some(m), Some(id)) => Some(Incoming::Request {
            id: id.clone(),
            method: m.to_string(),
            params: v.get("params").cloned().unwrap_or(Value::Null),
        }),
        (Some(m), None) => Some(Incoming::Notification {
            method: m.to_string(),
            params: v.get("params").cloned().unwrap_or(Value::Null),
        }),
        (None, Some(id)) => {
            let id = id
                .as_u64()
                .or_else(|| id.as_str().and_then(|s| s.parse().ok()))?;
            let result = match v.get("error").filter(|e| !e.is_null()) {
                Some(e) => Err(RpcError {
                    code: e["code"].as_i64().unwrap_or(-32603),
                    message: {
                        let message = e["message"].as_str();
                        let message = message.unwrap_or("The program reported an error.");
                        match e["data"]["details"].as_str() {
                            Some(more) if message == "Internal error" => {
                                format!("{message}: {more}")
                            }
                            _ => message.to_string(),
                        }
                    },
                }),
                None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
            };
            Some(Incoming::Response { id, result })
        }
        (None, None) => None,
    }
}

/// `program` as found on `PATH` (with Windows' `.cmd` and `.exe`, and the
/// folders a program started from the desktop misses, like Homebrew's).
#[cfg(not(target_arch = "wasm32"))]
pub fn find_program(program: &str) -> String {
    nex_lsp::install::which(program, None, "")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_string())
}

#[cfg(target_arch = "wasm32")]
pub fn find_program(program: &str) -> String {
    program.to_string()
}

/// Who a program is, and what it needs, for the fence around it
/// ([`crate::fence`]).
pub struct Who<'a> {
    pub kind: nex_fence::Kind,
    pub id: &'a str,
    pub name: &'a str,
    pub needs: nex_fence::Needs,
}

/// A running program spoken to in JSON-RPC.
pub struct Peer {
    stdin: Arc<Mutex<ChildStdin>>,
    child: Child,
    /// While it is watched for what it uses.
    #[cfg(not(target_arch = "wasm32"))]
    helper: Option<nex_helpers::Helper>,
    /// Why it was ended for that, for the thread that sees it end.
    #[cfg(not(target_arch = "wasm32"))]
    ending: Arc<Mutex<Option<nex_helpers::EndingOf>>>,
    next: u64,
    pub rx: Receiver<Incoming>,
}

impl Peer {
    /// Starts `program` with `args` and `env` in `cwd`; `wake` is called
    /// whenever it sends something.
    pub fn spawn(
        who: &Who,
        program: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&std::path::Path>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Peer, String> {
        if crate::platform::IS_WEB {
            return Err(format!("{program} is a program: it needs the desktop app."));
        }
        let found = find_program(program);
        // (what keeps the fence would say that it cannot start it, and name
        // itself)
        if cfg!(unix) && found == program && !program.contains('/') {
            return Err(format!(
                "Cannot start {program}: it was not found in any folder of the PATH that a new terminal has"
            ));
        }
        // one in WSL is limited there, by Linux
        #[cfg(not(target_arch = "wasm32"))]
        let in_wsl = super::wsl::limited(who, program, args)?;
        #[cfg(target_arch = "wasm32")]
        let in_wsl: Option<Vec<String>> = None;
        let mut cmd = match in_wsl {
            Some(_) => std::process::Command::new(&found),
            None => nex_fence::command(
                who.kind,
                who.id,
                who.name,
                std::path::Path::new(&found),
                &who.needs,
            )?,
        };
        let args = in_wsl.as_deref().unwrap_or(args);
        // a script's interpreter (npx's node) is beside it: put its folder
        // on PATH for a program started from the desktop, which lacks it
        if let Some(dir) = std::path::Path::new(&found)
            .parent()
            .filter(|d| d.is_absolute())
        {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
            if !dirs.iter().any(|d| d == dir) {
                dirs.insert(0, dir.to_path_buf());
                if let Ok(joined) = std::env::join_paths(dirs) {
                    cmd.env("PATH", joined);
                }
            }
        }
        cmd.args(args)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd.filter(|d| d.is_dir()) {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Cannot start {program}: {e}"))?;
        let stdin = child.stdin.take().ok_or("No input to the program")?;
        let stdout = child.stdout.take().ok_or("No output from the program")?;
        let stderr_pipe = child.stderr.take();
        let (tx, rx) = std::sync::mpsc::channel();
        let stderr = Arc::new(Mutex::new(String::new()));
        let wake = Arc::new(wake);
        if let Some(mut pipe) = stderr_pipe {
            let keep = stderr.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut s) = keep.lock() {
                        s.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if s.len() > 8000 {
                            let mut cut = s.len() - 4000;
                            while !s.is_char_boundary(cut) {
                                cut += 1;
                            }
                            s.drain(..cut);
                        }
                    }
                }
            });
        }
        let w = wake.clone();
        let tail = stderr.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let ending: Arc<Mutex<Option<nex_helpers::EndingOf>>> = Arc::default();
        #[cfg(not(target_arch = "wasm32"))]
        let ended = ending.clone();
        let why = move || {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(e) = ended.lock().ok().and_then(|e| e.as_ref()?.get()) {
                return format!("The program was {e}.");
            }
            last_lines(&tail)
        };
        std::thread::spawn(move || read_loop(stdout, &tx, &*w, &why));
        Ok(Peer {
            stdin: Arc::new(Mutex::new(stdin)),
            child,
            #[cfg(not(target_arch = "wasm32"))]
            helper: None,
            #[cfg(not(target_arch = "wasm32"))]
            ending,
            next: 1,
            rx,
        })
    }

    /// Has it stopped when it uses too much memory, and listed as `name`
    /// in Helper Programs.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn watch(&mut self, kind: nex_helpers::Kind, name: &str, folder: Option<&std::path::Path>) {
        let folder = folder.map(|f| f.to_path_buf());
        let helper = nex_helpers::Helper::watch(kind, name, folder, self.child.id());
        if let Ok(mut e) = self.ending.lock() {
            *e = Some(helper.ending());
        }
        self.helper = Some(helper);
    }

    fn write(&self, v: &Value) {
        if let Ok(mut s) = self.stdin.lock() {
            let mut line = v.to_string();
            line.push('\n');
            let _ = s.write_all(line.as_bytes());
            let _ = s.flush();
        }
    }

    /// Sends a request; its answer comes as [`Incoming::Response`] with
    /// the id returned.
    pub fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    pub fn respond(&self, id: &Value, result: Value) {
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    pub fn respond_error(&self, id: &Value, code: i64, message: &str) {
        self.write(
            &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        );
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        drop(self.helper.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The last lines of the error output.
fn last_lines(stderr: &Mutex<String>) -> String {
    stderr
        .lock()
        .map(|s| {
            let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
            lines[lines.len().saturating_sub(6)..].join("\n")
        })
        .unwrap_or_default()
}

fn read_loop(out: impl Read, tx: &Sender<Incoming>, wake: &dyn Fn(), why: &dyn Fn() -> String) {
    let mut reader = BufReader::new(out);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Some(m) = parse(&line) {
                    if tx.send(m).is_err() {
                        return;
                    }
                    wake();
                }
            }
        }
    }
    // give the error output a moment to arrive: it says why
    std::thread::sleep(std::time::Duration::from_millis(150));
    let _ = tx.send(Incoming::Closed(why()));
    wake();
}

/// Splits a command line into the program and its arguments, with
/// "double" and 'single' quotes keeping spaces.
pub fn split_command(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            None => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(cur);
    }
    out
}

/// The command line of a program and its arguments, quoted where needed.
pub fn join_command(program: &str, args: &[String]) -> String {
    std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(|a| {
            if a.is_empty() || a.contains(char::is_whitespace) {
                format!("\"{a}\"")
            } else {
                a.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `KEY=value` lines (or `KEY=value KEY2=value` on one line) as pairs.
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    split_command(&text.replace('\n', " "))
        .into_iter()
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            let k = k.trim();
            (!k.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_told_apart() {
        assert_eq!(
            parse(r#"{"jsonrpc":"2.0","id":3,"result":{"a":1}}"#),
            Some(Incoming::Response {
                id: 3,
                result: Ok(json!({ "a": 1 }))
            })
        );
        assert_eq!(
            parse(
                r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32000,"message":"Authentication required"}}"#
            ),
            Some(Incoming::Response {
                id: 4,
                result: Err(RpcError {
                    code: -32000,
                    message: "Authentication required".into()
                })
            })
        );
        assert_eq!(
            parse(
                r#"{"jsonrpc":"2.0","id":"x1","method":"fs/read_text_file","params":{"path":"/a"}}"#
            ),
            Some(Incoming::Request {
                id: json!("x1"),
                method: "fs/read_text_file".into(),
                params: json!({ "path": "/a" })
            })
        );
        assert_eq!(
            parse(r#"{"jsonrpc":"2.0","method":"session/update","params":{}}"#),
            Some(Incoming::Notification {
                method: "session/update".into(),
                params: json!({})
            })
        );
        assert_eq!(parse("npm warn something"), None);
    }

    #[test]
    fn command_lines_split_and_join() {
        assert_eq!(
            split_command("npx -y @zed-industries/claude-agent-acp"),
            vec!["npx", "-y", "@zed-industries/claude-agent-acp"]
        );
        assert_eq!(
            split_command(r#""C:\Program Files\x.exe" --dir 'a b' """#),
            vec![r"C:\Program Files\x.exe", "--dir", "a b", ""]
        );
        assert_eq!(
            join_command("my tool", &["a".into(), "b c".into()]),
            "\"my tool\" a \"b c\""
        );
        assert_eq!(
            parse_env("A=1 B=\"two words\"\nC="),
            vec![
                ("A".into(), "1".into()),
                ("B".into(), "two words".into()),
                ("C".into(), String::new())
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_spoken_to() {
        // `cat` answers every line with itself: a request comes back as one
        let who = Who {
            kind: nex_fence::Kind::Mcp,
            id: "cat",
            name: "cat",
            needs: Default::default(),
        };
        let mut p = Peer::spawn(&who, "cat", &[], &[], None, || {}).expect("cat runs");
        let id = p.request("ping", json!({}));
        match p.rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Incoming::Request {
                id: got, method, ..
            }) => {
                assert_eq!(got, json!(id));
                assert_eq!(method, "ping");
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
