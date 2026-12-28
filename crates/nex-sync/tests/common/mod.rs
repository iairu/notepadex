//! A Dropbox app folder in memory, speaking the HTTP API the engine uses.

#![allow(dead_code)]

pub mod server;

use nex_sync::{
    content_hash, EmbeddedHost, FolderHost, HttpRequest, HttpResponse, Platform, Progress,
};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone)]
pub struct File {
    pub display: String,
    pub bytes: Vec<u8>,
    pub rev: String,
}

#[derive(Default)]
pub struct Cloud {
    /// By lowercase path.
    pub files: BTreeMap<String, File>,
    log: Vec<Value>,
    revs: u64,
    pub access_tokens: Vec<String>,
    pub revoked: bool,
    pub offline: bool,
    pub reset_cursors: bool,
    pub refuse_uploads: bool,
    /// When set, a move keeps the revision of the file.
    pub move_keeps_rev: bool,
    pub now_ms: u64,
    /// Every request, as "METHOD url".
    pub requests: Vec<String>,
}

impl Cloud {
    pub fn new() -> Rc<RefCell<Cloud>> {
        Rc::new(RefCell::new(Cloud {
            now_ms: 1_800_000_000_000,
            ..Default::default()
        }))
    }

    pub fn count(&self, what: &str) -> usize {
        self.requests.iter().filter(|r| r.contains(what)).count()
    }

    pub fn paths(&self) -> Vec<String> {
        self.files.values().map(|f| f.display.clone()).collect()
    }

    fn meta(file: &File) -> Value {
        json!({
            ".tag": "file",
            "name": file.display.rsplit('/').next().unwrap(),
            "path_display": file.display,
            "path_lower": file.display.to_lowercase(),
            "rev": file.rev,
            "size": file.bytes.len(),
            "content_hash": content_hash(&file.bytes),
        })
    }

    fn put(&mut self, display: &str, bytes: Vec<u8>, keep_rev: Option<String>) -> Value {
        self.revs += 1;
        let file = File {
            display: display.to_owned(),
            bytes,
            rev: keep_rev.unwrap_or_else(|| format!("rev{:04}", self.revs)),
        };
        let meta = Self::meta(&file);
        self.files.insert(display.to_lowercase(), file);
        self.log.push(meta.clone());
        meta
    }

    fn remove(&mut self, path: &str) -> bool {
        let lower = path.to_lowercase();
        let prefix = format!("{lower}/");
        let gone: Vec<String> = self
            .files
            .keys()
            .filter(|k| **k == lower || k.starts_with(&prefix))
            .cloned()
            .collect();
        for k in &gone {
            self.files.remove(k);
            self.log.push(json!({ ".tag": "deleted", "path_lower": k }));
        }
        if gone.iter().any(|k| *k != lower) {
            self.log
                .push(json!({ ".tag": "deleted", "path_lower": lower }));
        }
        !gone.is_empty()
    }
}

/// What a service can do that its users do not want.
impl Cloud {
    /// The encrypted files of a document, session, folder...
    pub fn inside(&self, folder: &str) -> Vec<String> {
        let inside = format!("{folder}/");
        let paths = self.files.keys().filter(|k| k.starts_with(&inside));
        paths.cloned().collect()
    }

    /// Goes back to an earlier state, or takes files away.
    pub fn roll_back(&mut self, path: &str, to: Option<&File>) {
        match to {
            Some(file) => {
                self.put(&file.display, file.bytes.clone(), None);
            }
            None => {
                self.remove(path);
            }
        }
    }
}

fn respond(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".into(), "application/json".into())],
        body: body.to_string().into_bytes(),
    }
}

fn conflict(summary: &str) -> HttpResponse {
    respond(409, json!({ "error_summary": summary, "error": {} }))
}

fn form(body: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(body)
        .split('&')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            let mut out = Vec::new();
            let mut bytes = v.bytes();
            while let Some(b) = bytes.next() {
                if b == b'%' {
                    let hex = [bytes.next()?, bytes.next()?];
                    out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
                } else {
                    out.push(b);
                }
            }
            Some((k.to_owned(), String::from_utf8(out).ok()?))
        })
        .collect()
}

/// One device: its own randomness, the shared cloud.
pub struct Device {
    pub cloud: Rc<RefCell<Cloud>>,
    seed: Cell<u64>,
    /// What [`Platform::store_base`] kept.
    pub bases: RefCell<BTreeMap<String, Vec<u8>>>,
    /// What [`Platform::store_newest`] kept.
    pub newest: RefCell<Option<String>>,
    /// Its synced folders.
    pub folders: Option<Box<dyn FolderHost>>,
    /// The files its documents embed.
    pub embedded: Option<Box<dyn EmbeddedHost>>,
    /// [`Platform::at_once`].
    pub at_once: Cell<usize>,
    /// What [`Platform::progress`] was told.
    pub progress: RefCell<Vec<Progress>>,
}

impl Device {
    pub fn new(cloud: &Rc<RefCell<Cloud>>, seed: u64) -> Device {
        Device {
            cloud: cloud.clone(),
            seed: Cell::new(seed),
            bases: RefCell::default(),
            newest: RefCell::default(),
            folders: None,
            embedded: None,
            at_once: Cell::new(1),
            progress: RefCell::default(),
        }
    }
}

impl Platform for Device {
    fn folders(&self) -> Option<&dyn FolderHost> {
        self.folders.as_deref()
    }

    fn embedded(&self) -> Option<&dyn EmbeddedHost> {
        self.embedded.as_deref()
    }

    fn at_once(&self) -> usize {
        self.at_once.get()
    }

    fn progress(&self, progress: Progress) {
        self.progress.borrow_mut().push(progress);
    }

    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let mut cloud = self.cloud.borrow_mut();
        cloud
            .requests
            .push(format!("{} {}", request.method, request.url));
        if cloud.offline {
            return Err("offline".into());
        }
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        };
        if request.url == "https://api.dropboxapi.com/oauth2/token" {
            let form = form(&request.body);
            assert_eq!(form["client_id"], "app-key");
            let ok = match form["grant_type"].as_str() {
                "authorization_code" => form["code"] == "CODE" && form["code_verifier"].len() >= 43,
                "refresh_token" => form["refresh_token"] == "REFRESH" && !cloud.revoked,
                _ => false,
            };
            if !ok {
                return Ok(respond(400, json!({ "error": "invalid_grant" })));
            }
            let token = format!("access{}", cloud.access_tokens.len());
            cloud.access_tokens.push(token.clone());
            return Ok(respond(
                200,
                json!({
                    "access_token": token,
                    "expires_in": 14400,
                    "refresh_token": "REFRESH",
                    "account_id": "dbid:1",
                    "token_type": "bearer",
                }),
            ));
        }
        if request.url == "https://notify.dropboxapi.com/2/files/list_folder/longpoll" {
            // Dropbox refuses a token here.
            assert!(header("Authorization").is_none());
            let arg: Value = serde_json::from_slice(&request.body).unwrap();
            assert!((30..=480).contains(&arg["timeout"].as_u64().unwrap()));
            let from: usize = arg["cursor"].as_str().unwrap()[1..].parse().unwrap();
            return Ok(respond(200, json!({ "changes": from < cloud.log.len() })));
        }
        let bearer = header("Authorization").unwrap_or_default();
        let token = bearer.strip_prefix("Bearer ").unwrap_or_default();
        if cloud.revoked || !cloud.access_tokens.iter().any(|t| t == token) {
            return Ok(respond(
                401,
                json!({ "error_summary": "invalid_access_token/" }),
            ));
        }
        let endpoint = request
            .url
            .split("/2/")
            .nth(1)
            .unwrap_or_default()
            .to_owned();
        let arg: Value = match header("Dropbox-API-Arg") {
            Some(arg) => {
                assert!(arg.is_ascii());
                serde_json::from_str(&arg).unwrap()
            }
            None => serde_json::from_slice(&request.body).unwrap_or(Value::Null),
        };
        Ok(match endpoint.as_str() {
            "files/list_folder" => {
                assert_eq!(arg["path"], "");
                assert_eq!(arg["recursive"], true);
                let entries: Vec<Value> = cloud.files.values().map(Cloud::meta).collect();
                respond(
                    200,
                    json!({ "entries": entries, "cursor": format!("c{}", cloud.log.len()), "has_more": false }),
                )
            }
            "files/list_folder/continue" => {
                if cloud.reset_cursors {
                    cloud.reset_cursors = false;
                    return Ok(conflict("reset/.."));
                }
                let from: usize = arg["cursor"].as_str().unwrap()[1..].parse().unwrap();
                // Two entries a page, to exercise `has_more`.
                let to = (from + 2).min(cloud.log.len());
                respond(
                    200,
                    json!({
                        "entries": cloud.log[from..to],
                        "cursor": format!("c{to}"),
                        "has_more": to < cloud.log.len(),
                    }),
                )
            }
            "files/upload" if cloud.refuse_uploads => {
                respond(507, json!({ "error_summary": "insufficient_space" }))
            }
            "files/upload" => {
                let path = arg["path"].as_str().unwrap().to_owned();
                if arg["mode"] == "add" && cloud.files.contains_key(&path.to_lowercase()) {
                    return Ok(conflict("path/conflict/file/.."));
                }
                if let Some(rev) = arg["mode"]["update"].as_str() {
                    match cloud.files.get(&path.to_lowercase()) {
                        Some(f) if f.rev == rev => {}
                        _ => return Ok(conflict("path/conflict/file/..")),
                    }
                }
                respond(200, cloud.put(&path, request.body.clone(), None))
            }
            "files/download" => {
                let path = arg["path"].as_str().unwrap().to_lowercase();
                match cloud.files.get(&path) {
                    Some(file) => HttpResponse {
                        status: 200,
                        headers: vec![("dropbox-api-result".into(), Cloud::meta(file).to_string())],
                        body: file.bytes.clone(),
                    },
                    None => conflict("path/not_found/.."),
                }
            }
            "files/delete_v2" => {
                if cloud.remove(arg["path"].as_str().unwrap()) {
                    respond(200, json!({ "metadata": {} }))
                } else {
                    conflict("path_lookup/not_found/..")
                }
            }
            "files/move_v2" => {
                let from = arg["from_path"].as_str().unwrap().to_lowercase();
                let Some(file) = cloud.files.get(&from).cloned() else {
                    return Ok(conflict("from_lookup/not_found/.."));
                };
                cloud.files.remove(&from);
                cloud
                    .log
                    .push(json!({ ".tag": "deleted", "path_lower": from }));
                let keep = cloud.move_keeps_rev.then(|| file.rev.clone());
                let meta = cloud.put(arg["to_path"].as_str().unwrap(), file.bytes, keep);
                respond(200, json!({ "metadata": meta }))
            }
            "auth/token/revoke" => {
                cloud.revoked = true;
                respond(200, Value::Null)
            }
            other => panic!("unexpected endpoint {other}"),
        })
    }

    fn store_base(&self, id: &str, bytes: &[u8]) {
        self.bases.borrow_mut().insert(id.into(), bytes.to_vec());
    }

    fn load_base(&self, id: &str) -> Option<Vec<u8>> {
        self.bases.borrow().get(id).cloned()
    }

    fn drop_base(&self, id: Option<&str>) {
        match id {
            Some(id) => {
                self.bases.borrow_mut().remove(id);
            }
            None => self.bases.borrow_mut().clear(),
        }
    }

    fn store_newest(&self, text: &str) {
        *self.newest.borrow_mut() = Some(text.to_owned());
    }

    fn load_newest(&self) -> Option<String> {
        self.newest.borrow().clone()
    }

    fn drop_newest(&self) {
        *self.newest.borrow_mut() = None;
    }

    fn random_bytes(&self, buf: &mut [u8]) {
        for b in buf {
            // xorshift: different on every device, repeatable in a test.
            let mut x = self.seed.get();
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.seed.set(x);
            *b = x as u8;
        }
    }

    fn now_ms(&self) -> u64 {
        self.cloud.borrow().now_ms
    }
}
