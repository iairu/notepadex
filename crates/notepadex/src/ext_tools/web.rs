//! Runs slash commands and context servers of extensions in the web app
//! (`ext_host_web.rs`): those that need no other program than Node.js.
//! Context servers do not see the files of the project.

use super::{Configuration, Kind, Running, Source};
use crate::ext_host::{self, answer_later, ExtensionInfo};
use crate::palette::{SlashCompletion, SlashEntry};
use nex_ext::mcp::{self, Item};
use nex_lsp::web::{Program, ProgramSpec};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use wasm_bindgen_futures::spawn_local;

fn command_of(e: &SlashEntry) -> Value {
    json!({
        "name": e.name,
        "description": e.description,
        "tooltipText": e.description,
        "requiresArgument": e.requires_argument,
    })
}

fn text_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// The completions of the argument of a slash command.
pub fn complete(
    info: &ExtensionInfo,
    command: &SlashEntry,
    args: Vec<String>,
    done: impl FnOnce(Result<Vec<SlashCompletion>, String>) + 'static,
) {
    let (info, args) = (info.clone(), json!([command_of(command), args]));
    spawn_local(async move {
        let list = ext_host::call(&info, "completeSlashCommandArgument", args).await;
        done(list.map(|v| {
            let list = v.as_array().into_iter().flatten();
            list.map(|c| SlashCompletion {
                label: text_of(&c["label"]),
                new_text: text_of(&c["newText"]),
                run: c["runCommand"].as_bool().unwrap_or(false),
            })
            .collect()
        }));
    });
}

/// The output of a slash command.
pub fn slash(
    info: &ExtensionInfo,
    command: &SlashEntry,
    args: Vec<String>,
    root: Option<PathBuf>,
    done: impl FnOnce(Result<String, String>) + 'static,
) {
    let root = root.map(|r| ext_host::worktree(&r));
    let (info, args) = (info.clone(), json!([command_of(command), args, root]));
    spawn_local(async move {
        let out = ext_host::call(&info, "runSlashCommand", args).await;
        done(out.map(|v| text_of(&v["text"])));
    });
}

/// What the extension says about setting up its context server `id`.
pub fn configuration(
    info: &ExtensionInfo,
    id: &str,
    done: impl FnOnce(Result<Option<Configuration>, String>) + 'static,
) {
    let (info, args) = (info.clone(), json!([id, { "$project": 1 }]));
    spawn_local(async move {
        let said = ext_host::call(&info, "contextServerConfiguration", args).await;
        done(said.map(|c| {
            c.is_object().then(|| Configuration {
                installation_instructions: text_of(&c["installationInstructions"]),
                default_settings: text_of(&c["defaultSettings"]),
            })
        }));
    });
}

type Answer = Box<dyn FnOnce(Result<Value, String>)>;

/// The conversation with a context server.
#[derive(Default)]
struct Talk {
    program: RefCell<Option<Program>>,
    waiting: RefCell<HashMap<u64, Answer>>,
    last: Cell<u64>,
    /// The last line it printed.
    printed: RefCell<String>,
    ended: RefCell<Option<String>>,
}

impl Talk {
    fn post(&self, message: Value) {
        if let Some(p) = &*self.program.borrow() {
            p.post(&message);
        }
    }

    fn received(&self, message: Value) {
        let id = &message["id"];
        if let Some(method) = message["method"].as_str() {
            // a request from the server: answer the ones a client without
            // roots or sampling can
            if !id.is_null() {
                let mut reply = json!({ "jsonrpc": "2.0", "id": id });
                match method {
                    "ping" => reply["result"] = json!({}),
                    "roots/list" => reply["result"] = json!({ "roots": [] }),
                    _ => reply["error"] = json!({ "code": -32601, "message": "method not found" }),
                }
                self.post(reply);
            }
            return;
        }
        let waiting = id
            .as_u64()
            .and_then(|i| self.waiting.borrow_mut().remove(&i));
        let Some(answer) = waiting else { return };
        answer(match message.get("error") {
            Some(e) => Err(e["message"].as_str().map_or(e.to_string(), str::to_string)),
            None => Ok(message["result"].clone()),
        });
    }

    fn end(&self, why: String) {
        let printed = self.printed.borrow().clone();
        let why = match printed.as_str() {
            "" => format!("the context server stopped: {why}"),
            p => format!("the context server stopped: {why}: {p}"),
        };
        *self.ended.borrow_mut() = Some(why.clone());
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        for answer in waiting.into_values() {
            answer(Err(why.clone()));
        }
    }
}

/// A running context server; it ends with the last of these.
#[derive(Clone)]
pub struct Client(Rc<Conversation>);

struct Conversation {
    talk: Rc<Talk>,
    /// What `initialize` answered.
    initialize: Value,
}

impl Drop for Conversation {
    fn drop(&mut self) {
        // (the program holds the callbacks, which hold the talk)
        let program = self.talk.program.borrow_mut().take();
        drop(program);
        self.talk
            .end(crate::native_lang::ui("it was stopped").into_owned());
    }
}

async fn request(talk: &Talk, method: &str, params: Value) -> Result<Value, String> {
    if let Some(why) = &*talk.ended.borrow() {
        return Err(why.clone());
    }
    let id = talk.last.get() + 1;
    talk.last.set(id);
    let (give, answer) = answer_later();
    talk.waiting.borrow_mut().insert(id, Box::new(give));
    talk.post(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    answer.await
}

impl Client {
    /// Calls a tool, fills in a prompt or reads a resource.
    pub fn ask(
        &self,
        kind: Kind,
        item: Item,
        args: Value,
        done: impl FnOnce(Result<String, String>) + 'static,
    ) {
        let talk = self.0.talk.clone();
        spawn_local(async move {
            let named = json!({ "name": item.name, "arguments": args });
            done(match kind {
                Kind::Tools => {
                    let r = request(&talk, "tools/call", named).await;
                    r.and_then(|r| mcp::tool_text(&r))
                }
                Kind::Prompts => {
                    let r = request(&talk, "prompts/get", named).await;
                    r.map(|r| mcp::prompt_text(&r))
                }
                Kind::Resources => {
                    let uri = json!({ "uri": item.detail["uri"] });
                    let r = request(&talk, "resources/read", uri).await;
                    r.map(|r| mcp::resource_text(&r))
                }
            });
        });
    }

    async fn items(&self, key: &str) -> Vec<Item> {
        let mut out = Vec::new();
        if self.0.initialize["capabilities"].get(key).is_none() {
            return out;
        }
        let mut params = json!({});
        for _ in 0..50 {
            let method = format!("{key}/list");
            let Ok(page) = request(&self.0.talk, &method, params).await else {
                break;
            };
            out.extend(mcp::items(&page, key));
            match page["nextCursor"].as_str() {
                Some(c) => params = json!({ "cursor": c }),
                None => break,
            }
        }
        out
    }
}

/// Starts context server `id`.
pub fn start(
    id: &str,
    source: Source,
    _cwd: Option<PathBuf>,
    done: impl FnOnce(Result<Running, String>) + 'static,
) {
    let id = id.to_string();
    spawn_local(async move { done(started(&id, source).await) });
}

async fn started(id: &str, source: Source) -> Result<Running, String> {
    let Source::Extension(info) = source else {
        return Err("a browser starts no programs".into());
    };
    let args = json!([id, { "$project": 1 }]);
    let command = ext_host::call(&info, "contextServerCommand", args).await?;
    let command = ext_host::allowed(&info, &command).await?;
    let talk = Rc::new(Talk::default());
    let spec = ProgramSpec {
        extension: &info.id,
        args: &command.args,
        env: &command.env,
        root: None,
        lines: true,
    };
    let (received, printed, ended) = (talk.clone(), talk.clone(), talk.clone());
    let program = Program::start(
        &spec,
        move |text| {
            if let Ok(message) = serde_json::from_str(&text) {
                received.received(message);
            }
        },
        move |line| *printed.printed.borrow_mut() = line,
        move |why| ended.end(why),
    );
    *talk.program.borrow_mut() = Some(program);
    // (from here on it ends when this function fails)
    let mut conversation = Conversation {
        talk,
        initialize: Value::Null,
    };
    let hello = json!({
        "protocolVersion": mcp::PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": { "name": "NotepadEX", "version": env!("CARGO_PKG_VERSION") },
    });
    conversation.initialize = request(&conversation.talk, "initialize", hello).await?;
    conversation
        .talk
        .post(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let client = Client(Rc::new(conversation));
    Ok(Running {
        name: mcp::server_name(&client.0.initialize),
        tools: client.items("tools").await,
        prompts: client.items("prompts").await,
        resources: client.items("resources").await,
        client,
    })
}
