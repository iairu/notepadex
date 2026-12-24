//! The interactive widgets of ipywidgets: sliders, buttons, boxes...
//!
//! A widget lives in the kernel and has a twin here, a [`Model`]: a bag of
//! named values both sides change and tell each other about in "comm"
//! messages. An output shows one by its id ([`crate::Output::widget`]).
//! What the twin looks like is up to the program.
//!
//! A notebook keeps the models its outputs show in its metadata, so they
//! can be drawn (and not used) when it is opened again.

use crate::output::{self, Output};
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};

/// What a widget's id is written as inside another widget's values.
const REF: &str = "IPY_MODEL_";
/// The notebook metadata the models are kept in.
const STATE_TYPE: &str = "application/vnd.jupyter.widget-state+json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommKind {
    Open,
    Message,
    Close,
}

/// A comm message of a kernel.
#[derive(Debug, Clone, PartialEq)]
pub struct Comm {
    pub kind: CommKind,
    pub id: String,
    /// Who it is for (`jupyter.widget`), when it opens.
    pub target: String,
    pub data: Value,
    pub buffers: Vec<Vec<u8>>,
}

impl Comm {
    /// From a message of the kernel's IOPub channel.
    pub fn from_message(msg_type: &str, content: &Value, buffers: Vec<Vec<u8>>) -> Option<Comm> {
        let kind = match msg_type {
            "comm_open" => CommKind::Open,
            "comm_msg" => CommKind::Message,
            "comm_close" => CommKind::Close,
            _ => return None,
        };
        Some(Comm {
            kind,
            id: content["comm_id"].as_str()?.to_string(),
            target: content["target_name"].as_str().unwrap_or("").to_string(),
            data: content["data"].clone(),
            buffers,
        })
    }
}

/// A widget's twin.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub state: Map<String, Value>,
    /// The values that are bytes (a picture's), by name.
    pub bytes: HashMap<String, Vec<u8>>,
    /// What an Output widget has caught.
    pub outputs: Vec<Output>,
    /// Counts the changes, for what is drawn from it and kept.
    pub rev: u64,
    /// The kernel it lives in runs: it can be used.
    pub live: bool,
    /// Its outputs go when the next one comes.
    clearing: bool,
}

impl Model {
    /// `IntSliderModel`.
    pub fn name(&self) -> &str {
        self.text("_model_name")
    }

    pub fn text(&self, key: &str) -> &str {
        self.state.get(key).and_then(Value::as_str).unwrap_or("")
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        self.state.get(key).and_then(Value::as_f64)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.state
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// The strings of a list (`_options_labels`).
    pub fn texts(&self, key: &str) -> Vec<String> {
        let list = self.state.get(key).and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), String::from))
            .collect()
    }

    /// The widgets a value names (`children`, `layout`).
    pub fn refs(&self, key: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(v) = self.state.get(key) {
            find_refs(v, &mut out);
        }
        out
    }

    /// Adds the widgets it shows to `out`.
    fn lead_to(&self, out: &mut Vec<String>) {
        self.state.values().for_each(|v| find_refs(v, out));
        let shown = self.outputs.iter().filter_map(Output::widget);
        out.extend(shown.map(String::from));
    }

    fn take(&mut self, data: &Value, buffers: Vec<Vec<u8>>) {
        self.rev += 1;
        if let Some(o) = data["state"].as_object() {
            for (k, v) in o {
                self.bytes.remove(k);
                self.state.insert(k.clone(), v.clone());
                if k == "outputs" {
                    let list = v.as_array().into_iter().flatten();
                    // (joined as they are shown: `append_stdout` adds a stream
                    // of its own each time)
                    self.outputs.clear();
                    for o in list.filter_map(Output::from_json) {
                        output::push(&mut self.outputs, o);
                    }
                }
            }
        }
        // bytes come beside the values, with the place of each
        let paths = data["buffer_paths"].as_array().into_iter().flatten();
        for (path, bytes) in paths.zip(buffers) {
            if let Some([Value::String(key)]) = path.as_array().map(Vec::as_slice) {
                self.bytes.insert(key.clone(), bytes);
            }
        }
    }
}

fn find_refs(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.extend(s.strip_prefix(REF).map(String::from)),
        Value::Array(a) => a.iter().for_each(|v| find_refs(v, out)),
        Value::Object(o) => o.values().for_each(|v| find_refs(v, out)),
        _ => {}
    }
}

/// Something to tell the kernel ([`crate::kernel::Kernel::comm`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    /// The run it belongs to: see [`Widgets::exec`].
    pub exec: u64,
    pub id: String,
    pub data: Value,
    pub buffers: Vec<Vec<u8>>,
}

/// The widgets of a document.
#[derive(Debug, Default)]
pub struct Widgets {
    models: HashMap<String, Model>,
    /// Those the kernel has closed: nothing shows where they were.
    closed: HashSet<String>,
    /// What the kernel is not told yet. It is told one thing at a time, so
    /// that a slider that is dragged does not leave it far behind.
    queue: VecDeque<Outgoing>,
    waiting: bool,
    /// The run whose output is being used: what the kernel shows because of
    /// it goes there.
    pub exec: u64,
    /// A kernel has made widgets, so there are some to save.
    pub made: bool,
}

impl Widgets {
    pub fn get(&self, id: &str) -> Option<&Model> {
        self.models.get(id)
    }

    pub fn is_closed(&self, id: &str) -> bool {
        self.closed.contains(id)
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// A widget made, changed or closed by the kernel.
    pub fn apply(&mut self, c: Comm) {
        match c.kind {
            CommKind::Open => {
                if c.target != "jupyter.widget" {
                    return;
                }
                let mut m = Model {
                    live: true,
                    ..Model::default()
                };
                m.take(&c.data, c.buffers);
                let link = m.name().ends_with("LinkModel").then(|| pair(&m, "source"));
                self.closed.remove(&c.id);
                self.models.insert(c.id, m);
                self.made = true;
                if let Some(Some((id, key))) = link {
                    self.follow(&id, &key);
                }
            }
            CommKind::Message => {
                // (an echo_update is what we said ourselves)
                if c.data["method"] != "update" {
                    return;
                }
                let Some(m) = self.models.get_mut(&c.id) else {
                    return;
                };
                let keys: Vec<String> = c.data["state"]
                    .as_object()
                    .map(|o| o.keys().cloned().collect())
                    .unwrap_or_default();
                m.take(&c.data, c.buffers);
                for k in keys {
                    self.follow(&c.id, &k);
                }
            }
            CommKind::Close => {
                if self.models.remove(&c.id).is_some() {
                    self.closed.insert(c.id);
                }
            }
        }
    }

    /// The user changed a value.
    pub fn set(&mut self, id: &str, key: &str, value: Value) {
        self.set_with(id, key, value, Vec::new(), Vec::new());
    }

    /// [`Widgets::set`] with bytes in the value, each with its place there.
    pub fn set_with(
        &mut self,
        id: &str,
        key: &str,
        value: Value,
        paths: Vec<Value>,
        buffers: Vec<Vec<u8>>,
    ) {
        let Some(m) = self.models.get_mut(id) else {
            return;
        };
        if paths.is_empty() && m.state.get(key) == Some(&value) {
            return;
        }
        m.state.insert(key.to_string(), value.clone());
        if !m.live {
            return;
        }
        // a newer value of the same widget takes the place of one that waits
        let last = self.queue.back_mut().filter(|o| {
            o.id == id && o.data["method"] == "update" && o.buffers.is_empty() && buffers.is_empty()
        });
        match last {
            Some(o) => o.data["state"][key] = value,
            None => self.queue.push_back(Outgoing {
                exec: self.exec,
                id: id.to_string(),
                data: json!({"method": "update", "state": {key: value}, "buffer_paths": paths}),
                buffers,
            }),
        }
        self.follow(id, key);
    }

    /// The user did something that is no value: `click`, `submit`.
    pub fn event(&mut self, id: &str, event: &str) {
        self.queue.push_back(Outgoing {
            exec: self.exec,
            id: id.to_string(),
            data: json!({"method": "custom", "content": {"event": event}}),
            buffers: Vec::new(),
        });
    }

    /// What to tell the kernel now; [`Widgets::told`] when it has dealt
    /// with it.
    pub fn to_tell(&mut self) -> Option<Outgoing> {
        if self.waiting {
            return None;
        }
        let next = self.queue.pop_front();
        self.waiting = next.is_some();
        next
    }

    pub fn told(&mut self) {
        self.waiting = false;
    }

    /// Their kernel is gone: they show, and can no longer be used.
    pub fn stop(&mut self) {
        self.models.values_mut().for_each(|m| m.live = false);
        self.waiting = false;
        self.queue.clear();
    }

    /// Forgets the widgets of kernels that are gone, except those that
    /// `shown` leads to. (A kernel that runs still has its own, and may show
    /// them again.)
    pub fn keep(&mut self, shown: Vec<String>) {
        let mut keep = HashSet::new();
        let mut todo = shown;
        while let Some(id) = todo.pop() {
            if !keep.insert(id.clone()) {
                continue;
            }
            if let Some(m) = self.models.get(&id) {
                m.lead_to(&mut todo);
            }
        }
        self.models.retain(|id, m| m.live || keep.contains(id));
        self.closed.retain(|id| keep.contains(id));
    }

    /// `jslink`: the values tied to `key` of widget `id` follow it.
    fn follow(&mut self, id: &str, key: &str) {
        let at = (id.to_string(), key.to_string());
        let mut targets = Vec::new();
        for m in self.models.values() {
            let both = match m.name() {
                "LinkModel" => true,
                "DirectionalLinkModel" => false,
                _ => continue,
            };
            let (Some(a), Some(b)) = (pair(m, "source"), pair(m, "target")) else {
                continue;
            };
            if a == at {
                targets.push(b);
            } else if both && b == at {
                targets.push(a);
            }
        }
        if targets.is_empty() {
            return;
        }
        let Some(value) = self.models.get(id).and_then(|m| m.state.get(key)).cloned() else {
            return;
        };
        for (id, key) in targets {
            // (one that has the value already ends the round)
            self.set(&id, &key, value.clone());
        }
    }

    // ---- Output widgets ----

    fn catcher(&mut self, parent: &str) -> Option<(&String, &mut Model)> {
        if parent.is_empty() {
            return None;
        }
        self.models
            .iter_mut()
            .find(|(_, m)| m.name() == "OutputModel" && m.text("msg_id") == parent)
    }

    /// Gives an output that answers request `parent` to the Output widget
    /// that asked for those; false when none did.
    pub fn catch(&mut self, parent: &str, o: &Output) -> bool {
        let Some((id, m)) = self.catcher(parent) else {
            return false;
        };
        if std::mem::take(&mut m.clearing) {
            m.outputs.clear();
        }
        output::push(&mut m.outputs, o.clone());
        m.rev += 1;
        let id = id.clone();
        self.tell_outputs(&id);
        true
    }

    /// The same for `clear_output`.
    pub fn catch_clear(&mut self, parent: &str, wait: bool) -> bool {
        let Some((id, m)) = self.catcher(parent) else {
            return false;
        };
        m.clearing = wait;
        if !wait {
            m.outputs.clear();
            m.rev += 1;
            let id = id.clone();
            self.tell_outputs(&id);
        }
        true
    }

    /// The kernel's side adds to the outputs it knows of.
    fn tell_outputs(&mut self, id: &str) {
        let Some(m) = self.models.get(id) else {
            return;
        };
        let list = Value::Array(m.outputs.iter().map(Output::to_json).collect());
        self.set(id, "outputs", list);
    }

    // ---- notebooks ----

    /// The widgets kept in a notebook's metadata.
    pub fn from_notebook(notebook: &Value) -> Widgets {
        let mut out = Widgets::default();
        let kept = notebook["metadata"]["widgets"][STATE_TYPE]["state"].as_object();
        for (id, v) in kept.into_iter().flatten() {
            let mut m = Model::default();
            m.take(v, Vec::new());
            m.state
                .entry("_model_name")
                .or_insert_with(|| v["model_name"].clone());
            for b in v["buffers"].as_array().into_iter().flatten() {
                let data = b["data"].as_str().unwrap_or("");
                let bytes = match b["encoding"].as_str() {
                    Some("hex") => (0..data.len() / 2)
                        .filter_map(|i| u8::from_str_radix(data.get(i * 2..i * 2 + 2)?, 16).ok())
                        .collect(),
                    _ => base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .unwrap_or_default(),
                };
                if let Some([Value::String(key)]) = b["path"].as_array().map(Vec::as_slice) {
                    m.bytes.insert(key.clone(), bytes);
                }
            }
            out.models.insert(id.clone(), m);
        }
        out
    }

    /// Puts the widgets that `shown` leads to in a notebook's metadata.
    pub fn to_notebook(&self, notebook: &mut Value, shown: Vec<String>) {
        let mut todo = shown;
        let mut state = Map::new();
        while let Some(id) = todo.pop() {
            let Some(m) = self.models.get(&id).filter(|_| !state.contains_key(&id)) else {
                continue;
            };
            m.lead_to(&mut todo);
            let mut kept = json!({
                "model_module": m.text("_model_module"),
                "model_module_version": m.text("_model_module_version"),
                "model_name": m.name(),
                "state": m.state,
            });
            if !m.bytes.is_empty() {
                let mut keys: Vec<&String> = m.bytes.keys().collect();
                keys.sort();
                let list = keys.into_iter().map(|k| {
                    let data = base64::engine::general_purpose::STANDARD.encode(&m.bytes[k]);
                    json!({"data": data, "encoding": "base64", "path": [k]})
                });
                kept["buffers"] = list.collect();
            }
            state.insert(id, kept);
        }
        let Some(meta) = notebook["metadata"].as_object_mut() else {
            return;
        };
        if state.is_empty() {
            if let Some(w) = meta.get_mut("widgets").and_then(Value::as_object_mut) {
                w.remove(STATE_TYPE);
                if w.is_empty() {
                    meta.remove("widgets");
                }
            }
            return;
        }
        let widgets = meta.entry("widgets").or_insert_with(|| json!({}));
        widgets[STATE_TYPE] = json!({"state": state, "version_major": 2, "version_minor": 0});
    }
}

/// The widget and the value one end of a link names.
fn pair(m: &Model, end: &str) -> Option<(String, String)> {
    let v = m.state.get(end)?;
    let id = v[0].as_str()?.strip_prefix(REF)?;
    Some((id.to_string(), v[1].as_str()?.to_string()))
}
