//! The engine with Google Drive and OneDrive: in-memory servers that speak
//! the parts of their HTTP APIs the engine uses, and the same scenarios
//! for each.

use nex_sync::{
    content_hash, quick_xor_hash, Action, Client, FolderHost, HttpRequest, HttpResponse, Platform,
    Provider, SyncEngine,
};
use pollster::block_on;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

const GRAPH_ROOT: &str = "https://graph.microsoft.com/v1.0/me/drive/special/approot";

#[derive(Clone)]
struct File {
    id: String,
    /// The path (Drive: the name), as written.
    path: String,
    bytes: Vec<u8>,
    version: u64,
    properties: Value,
}

#[derive(Default)]
struct Server {
    provider: Option<Provider>,
    /// By lowercase path (OneDrive) or by id (Drive).
    files: BTreeMap<String, File>,
    next: u64,
    tokens: Vec<String>,
    /// OneDrive: ids of deleted items, by change number.
    deleted: Vec<(u64, String)>,
    /// OneDrive: `delta` is refused, as some work accounts do.
    no_delta: bool,
    requests: Vec<String>,
    /// Milliseconds that passed.
    clock: u64,
}

impl Server {
    fn new(provider: Provider) -> Rc<RefCell<Server>> {
        Rc::new(RefCell::new(Server {
            provider: Some(provider),
            ..Server::default()
        }))
    }

    fn tick(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// The documents, as "path=content", sorted.
    fn contents(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .files
            .values()
            .map(|f| {
                let path = f.path.trim_start_matches('/');
                format!("{path}={}", String::from_utf8_lossy(&f.bytes))
            })
            .collect();
        out.sort();
        out
    }

    fn count(&self, what: &str) -> usize {
        self.requests.iter().filter(|r| r.contains(what)).count()
    }
}

fn respond(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("content-type".into(), "application/json".into())],
        body: body.to_string().into_bytes(),
    }
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8(out).unwrap()
}

fn form(body: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(body)
        .split('&')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((k.to_owned(), decode(v)))
        })
        .collect()
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// The metadata and the content of a `multipart/related` upload.
fn multipart(content_type: &str, body: &[u8]) -> (Value, Vec<u8>) {
    let boundary = content_type.split("boundary=").nth(1).unwrap();
    let delimiter = format!("--{boundary}");
    let first = find(body, delimiter.as_bytes(), 0).unwrap();
    let json_start = find(body, b"\r\n\r\n", first).unwrap() + 4;
    let json_end = find(body, b"\r\n", json_start).unwrap();
    let metadata = serde_json::from_slice(&body[json_start..json_end]).unwrap();
    let second = find(body, delimiter.as_bytes(), json_end).unwrap();
    let content_start = find(body, b"\r\n\r\n", second).unwrap() + 4;
    let content_end = find(body, format!("\r\n{delimiter}--").as_bytes(), content_start).unwrap();
    (metadata, body[content_start..content_end].to_vec())
}

struct Device {
    server: Rc<RefCell<Server>>,
    seed: Cell<u64>,
    folders: Option<Box<dyn FolderHost>>,
}

impl Platform for Device {
    fn folders(&self) -> Option<&dyn FolderHost> {
        self.folders.as_deref()
    }

    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let mut server = self.server.borrow_mut();
        server
            .requests
            .push(format!("{} {}", request.method, request.url));
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        };
        let provider = server.provider.unwrap();
        let token_url = match provider {
            Provider::GoogleDrive => "https://oauth2.googleapis.com/token",
            _ => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        };
        if request.url == token_url {
            let form = form(&request.body);
            assert_eq!(form["client_id"], "client-id");
            match provider {
                Provider::GoogleDrive => assert_eq!(form["client_secret"], "client-secret"),
                _ => {
                    assert!(!form.contains_key("client_secret"));
                    assert!(form["scope"].contains("Files.ReadWrite.AppFolder"));
                }
            }
            let ok = match form["grant_type"].as_str() {
                "authorization_code" => form["code"] == "4/CODE",
                "refresh_token" => form["refresh_token"].starts_with("REFRESH"),
                _ => false,
            };
            if !ok {
                return Ok(respond(400, json!({ "error": "invalid_grant" })));
            }
            let token = format!("access{}", server.tokens.len());
            server.tokens.push(token.clone());
            let mut answer = json!({ "access_token": token, "expires_in": 3600 });
            // Google sends a refresh token once; Microsoft every time.
            if provider == Provider::OneDrive || form["grant_type"] == "authorization_code" {
                answer["refresh_token"] = json!(format!("REFRESH{}", server.tokens.len()));
            }
            return Ok(respond(200, answer));
        }
        if request.url.starts_with("https://dl.test/") {
            assert!(
                header("Authorization").is_none(),
                "a token for another host"
            );
            let id = &request.url["https://dl.test/".len()..];
            return Ok(match server.files.values().find(|f| f.id == id) {
                Some(f) => HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: f.bytes.clone(),
                },
                None => respond(404, json!({})),
            });
        }
        let bearer = header("Authorization").unwrap_or_default();
        let token = bearer.strip_prefix("Bearer ").unwrap_or_default();
        if !server.tokens.iter().any(|t| t == token) {
            return Ok(respond(
                401,
                json!({ "error": { "code": "InvalidAuthenticationToken" } }),
            ));
        }
        Ok(match provider {
            Provider::GoogleDrive => drive(&mut server, &request, header("Content-Type")),
            _ => graph(&mut server, &request, header("If-Match")),
        })
    }

    fn random_bytes(&self, buf: &mut [u8]) {
        for b in buf {
            let mut x = self.seed.get();
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.seed.set(x);
            *b = x as u8;
        }
    }

    fn now_ms(&self) -> u64 {
        1_800_000_000_000 + self.server.borrow().clock
    }
}

// ----- Google Drive ---------------------------------------------------------

fn drive_meta(f: &File) -> Value {
    json!({
        "id": f.id,
        "name": f.path,
        "version": f.version.to_string(),
        "size": f.bytes.len().to_string(),
        "appProperties": f.properties,
    })
}

fn drive(server: &mut Server, request: &HttpRequest, content_type: Option<String>) -> HttpResponse {
    let (url, query) = request.url.split_once('?').unwrap_or((&request.url, ""));
    const FILES: &str = "https://www.googleapis.com/drive/v3/files";
    const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
    const CHANGES: &str = "https://www.googleapis.com/drive/v3/changes";
    match (request.method, url) {
        ("GET", url) if url == format!("{CHANGES}/startPageToken") => {
            respond(200, json!({ "startPageToken": server.next.to_string() }))
        }
        ("GET", CHANGES) => {
            assert!(query.contains("spaces=appDataFolder"));
            let since = query.split("pageToken=").nth(1).unwrap();
            let since: u64 = since.split('&').next().unwrap().parse().unwrap();
            let changes: Vec<Value> = (since..server.next).map(|_| json!({})).collect();
            let next = server.next.to_string();
            respond(
                200,
                json!({ "changes": changes, "newStartPageToken": next }),
            )
        }
        ("GET", FILES) => {
            assert!(query.contains("spaces=appDataFolder"));
            let files: Vec<Value> = server.files.values().map(drive_meta).collect();
            respond(200, json!({ "files": files }))
        }
        ("POST", UPLOAD) | ("PATCH", _) if url.starts_with(UPLOAD) => {
            assert!(query.contains("uploadType=multipart"));
            let (metadata, bytes) = multipart(&content_type.unwrap(), &request.body);
            let version = server.tick();
            let id = match url.strip_prefix(UPLOAD).unwrap().strip_prefix('/') {
                Some(id) => {
                    if !server.files.contains_key(id) {
                        return respond(404, json!({ "error": { "message": "File not found" } }));
                    }
                    id.to_owned()
                }
                None => {
                    assert_eq!(metadata["parents"], json!(["appDataFolder"]));
                    format!("g{version}")
                }
            };
            let file = File {
                id: id.clone(),
                path: metadata["name"].as_str().unwrap().to_owned(),
                bytes,
                version,
                properties: metadata["appProperties"].clone(),
            };
            let meta = drive_meta(&file);
            server.files.insert(id, file);
            respond(200, meta)
        }
        (method, _) if url.starts_with(FILES) => {
            let id = decode(&url[FILES.len() + 1..]);
            if !server.files.contains_key(&id) {
                return respond(404, json!({ "error": { "message": "File not found" } }));
            }
            match method {
                "GET" if query.contains("alt=media") => HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: server.files[&id].bytes.clone(),
                },
                "GET" => respond(200, drive_meta(&server.files[&id])),
                "DELETE" => {
                    server.files.remove(&id);
                    server.tick();
                    HttpResponse {
                        status: 204,
                        headers: Vec::new(),
                        body: Vec::new(),
                    }
                }
                "PATCH" => {
                    let body: Value = serde_json::from_slice(&request.body).unwrap();
                    let version = server.tick();
                    let file = server.files.get_mut(&id).unwrap();
                    file.path = body["name"].as_str().unwrap().to_owned();
                    file.version = version;
                    respond(200, drive_meta(file))
                }
                other => panic!("unexpected {other} {url}"),
            }
        }
        _ => panic!("unexpected {} {}", request.method, request.url),
    }
}

// ----- OneDrive -------------------------------------------------------------

fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

fn folder_id(path: &str) -> String {
    if path.is_empty() {
        "ROOT".into()
    } else {
        format!("F{}", path.to_lowercase())
    }
}

fn graph_file(f: &File) -> Value {
    json!({
        "id": f.id,
        "name": f.path.rsplit('/').next().unwrap(),
        "eTag": format!("etag{}", f.version),
        "size": f.bytes.len(),
        "file": { "hashes": { "quickXorHash": quick_xor_hash(&f.bytes) } },
        "parentReference": { "id": folder_id(parent_path(&f.path)) },
    })
}

impl Server {
    /// Every folder that holds a file, with its parent.
    fn folders(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for f in self.files.values() {
            let mut p = parent_path(&f.path);
            while !p.is_empty() {
                out.entry(p.to_lowercase()).or_insert_with(|| p.to_owned());
                p = parent_path(p);
            }
        }
        out
    }

    fn graph_folder(path: &str) -> Value {
        json!({
            "id": folder_id(path),
            "name": path.rsplit('/').next().unwrap(),
            "folder": { "childCount": 1 },
            "parentReference": { "id": folder_id(parent_path(path)) },
        })
    }

    fn remove_under(&mut self, path: &str) -> bool {
        let lower = path.to_lowercase();
        let prefix = format!("{lower}/");
        let folders_before = self.folders();
        let gone: Vec<String> = self
            .files
            .keys()
            .filter(|k| **k == lower || k.starts_with(&prefix))
            .cloned()
            .collect();
        for k in &gone {
            let f = self.files.remove(k).unwrap();
            let n = self.tick();
            self.deleted.push((n, f.id));
        }
        // Folders left empty go too, as the deleted folder itself does.
        let folders_after = self.folders();
        for folder in folders_before.keys() {
            if !folders_after.contains_key(folder) {
                let n = self.tick();
                self.deleted.push((n, folder_id(folder)));
            }
        }
        !gone.is_empty()
    }
}

fn graph(server: &mut Server, request: &HttpRequest, if_match: Option<String>) -> HttpResponse {
    let url = request.url.as_str();
    let no_content = HttpResponse {
        status: 204,
        headers: Vec::new(),
        body: Vec::new(),
    };
    if url == format!("{GRAPH_ROOT}?$select=id") {
        return respond(200, json!({ "id": "ROOT" }));
    }
    if url == format!("{GRAPH_ROOT}/delta") || url.starts_with("https://graph.test/delta?") {
        if server.no_delta {
            return respond(400, json!({ "error": { "code": "invalidRequest" } }));
        }
        let since: u64 = url
            .split("token=")
            .nth(1)
            .map(|t| t.parse().unwrap())
            .unwrap_or(0);
        // Everything that exists (allowed: delta may repeat items), the
        // app folder first, and what was deleted since.
        let mut value = vec![json!({ "id": "ROOT", "name": "App", "folder": {} })];
        value.extend(server.folders().values().map(|p| Server::graph_folder(p)));
        value.extend(server.files.values().map(graph_file));
        if since > 0 {
            value.extend(
                server
                    .deleted
                    .iter()
                    .filter(|(n, _)| *n > since)
                    .map(|(_, id)| json!({ "id": id, "deleted": { "state": "deleted" } })),
            );
        }
        let link = format!("https://graph.test/delta?token={}", server.next);
        return respond(200, json!({ "value": value, "@odata.deltaLink": link }));
    }
    if url == format!("{GRAPH_ROOT}/children") || url.ends_with(":/children") {
        let folder = if url.ends_with(":/children") {
            format!(
                "/{}",
                decode(&url[GRAPH_ROOT.len() + 2..url.len() - ":/children".len()])
            )
        } else {
            String::new()
        };
        let lower = folder.to_lowercase();
        let mut value: Vec<Value> = server
            .folders()
            .values()
            .filter(|p| parent_path(p).to_lowercase() == lower)
            .map(|p| Server::graph_folder(p))
            .collect();
        value.extend(
            server
                .files
                .values()
                .filter(|f| parent_path(&f.path).to_lowercase() == lower)
                .map(graph_file),
        );
        return respond(200, json!({ "value": value }));
    }
    let rest = url.strip_prefix(&format!("{GRAPH_ROOT}:")).unwrap();
    let (path, action) = rest.split_once(':').unwrap();
    let path = decode(path);
    let lower = path.to_lowercase();
    match (request.method, action) {
        ("PUT", action) if action.starts_with("/content") => {
            let existing = server.files.get(&lower).cloned();
            if let Some(etag) = &if_match {
                match &existing {
                    Some(f) if format!("etag{}", f.version) == *etag => {}
                    _ => return respond(412, json!({ "error": { "code": "resourceModified" } })),
                }
            } else if action.contains("conflictBehavior=fail") {
                if existing.is_some() {
                    return respond(409, json!({ "error": { "code": "nameAlreadyExists" } }));
                }
            } else {
                assert!(action.contains("conflictBehavior=replace"));
            }
            let version = server.tick();
            let file = File {
                id: existing
                    .map(|f| f.id)
                    .unwrap_or_else(|| format!("o{version}")),
                path: path.clone(),
                bytes: request.body.clone(),
                version,
                properties: Value::Null,
            };
            let meta = graph_file(&file);
            server.files.insert(lower, file);
            respond(201, meta)
        }
        ("GET", "") => match server.files.get(&lower) {
            Some(f) => {
                let mut meta = graph_file(f);
                meta["@microsoft.graph.downloadUrl"] = json!(format!("https://dl.test/{}", f.id));
                respond(200, meta)
            }
            None => respond(404, json!({ "error": { "code": "itemNotFound" } })),
        },
        ("DELETE", "") => {
            server.remove_under(&path);
            no_content
        }
        ("PATCH", "") => {
            let Some(mut file) = server.files.remove(&lower) else {
                return respond(404, json!({ "error": { "code": "itemNotFound" } }));
            };
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            file.path = format!("{}/{}", parent_path(&path), body["name"].as_str().unwrap());
            file.version = server.tick();
            let meta = graph_file(&file);
            server.files.insert(file.path.to_lowercase(), file);
            respond(200, meta)
        }
        other => panic!("unexpected {other:?} {url}"),
    }
}

// ----- scenarios ------------------------------------------------------------

fn client(provider: Provider) -> Client {
    let secret = provider.wants_secret().then(|| "client-secret".to_owned());
    Client::new(provider, "client-id", secret)
}

fn linked(server: &Rc<RefCell<Server>>, seed: u64) -> (SyncEngine, Device) {
    let device = Device {
        server: server.clone(),
        seed: Cell::new(seed),
        folders: None,
    };
    let provider = server.borrow().provider.unwrap();
    let mut engine = SyncEngine::with_client(client(provider), None);
    let url = engine.begin_authorize(&device, Some("http://127.0.0.1:48735/"));
    let state = url
        .split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_owned();
    // A redirect carries the code percent-encoded.
    block_on(engine.finish_authorize(&device, "4%2FCODE", Some(&state))).unwrap();
    (engine, device)
}

fn sync(engine: &mut SyncEngine, device: &Device) -> Vec<Action> {
    let report = block_on(engine.sync_once(device));
    assert_eq!(report.error, None);
    report.actions
}

fn scenario(server: Rc<RefCell<Server>>) {
    let (mut a, da) = linked(&server, 1);
    let (mut b, db) = linked(&server, 2);
    let provider = a.provider();

    // Opened on A: opens on B.
    let id = a.open(&da, "plan.md", b"one".to_vec());
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(
        server.borrow().contents(),
        vec![format!("{id}/plan.md=one")]
    );
    assert_eq!(
        sync(&mut b, &db),
        vec![Action::Open {
            id: id.clone(),
            name: "plan.md".into(),
            bytes: b"one".to_vec(),
            base: None,
            file: None,
        }]
    );
    // Nothing more to do on either side.
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(sync(&mut b, &db), vec![]);

    // Edited on B: updated on A.
    b.update(&id, b"two".to_vec());
    assert_eq!(sync(&mut b, &db), vec![]);
    assert_eq!(
        sync(&mut a, &da),
        vec![Action::Update {
            id: id.clone(),
            name: "plan.md".into(),
            bytes: b"two".to_vec(),
            over: Some(b"one".to_vec()),
        }]
    );
    // The host reports what it applied: nothing to send.
    a.update(&id, b"two".to_vec());
    assert!(!a.has_pending());
    assert_eq!(a.agreed(), vec![(id.clone(), a.content_hash(b"two"))]);
    assert_eq!(a.content_hash(b"two"), provider.content_hash(b"two"));

    // Renamed on A: renamed on B.
    a.rename(&id, "plan v2.md");
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(
        server.borrow().contents(),
        vec![format!("{id}/plan v2.md=two")]
    );
    assert_eq!(
        sync(&mut b, &db),
        vec![Action::Rename {
            id: id.clone(),
            name: "plan v2.md".into()
        }]
    );

    // Edited on both: B's own version stays, A's comes as a conflict copy
    // there, and A then takes B's.
    a.update(&id, b"mine".to_vec());
    assert_eq!(sync(&mut a, &da), vec![]);
    b.update(&id, b"theirs".to_vec());
    assert_eq!(
        sync(&mut b, &db),
        vec![Action::Conflict {
            id: id.clone(),
            name: "plan v2.md".into(),
            bytes: b"mine".to_vec()
        }]
    );
    assert_eq!(
        server.borrow().contents(),
        vec![format!("{id}/plan v2.md=theirs")]
    );
    assert_eq!(
        sync(&mut a, &da),
        vec![Action::Update {
            id: id.clone(),
            name: "plan v2.md".into(),
            bytes: b"theirs".to_vec(),
            over: Some(b"mine".to_vec()),
        }]
    );

    // A window's session: a manifest the other device sees.
    a.attach(Some("00000000000000aa"));
    a.set_session(vec![id.clone()], Some(id.clone()), "Test");
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(sync(&mut b, &db), vec![]);
    let sessions = b.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "00000000000000aa");
    assert_eq!(sessions[0].docs, vec![(id.clone(), "plan v2.md".into())]);

    // Closed on B: leaves the cloud, and A.
    b.close(&id);
    assert_eq!(sync(&mut b, &db), vec![]);
    assert!(server
        .borrow()
        .contents()
        .iter()
        .all(|c| !c.starts_with(&id)));
    assert_eq!(sync(&mut a, &da), vec![Action::Close { id: id.clone() }]);
    assert_eq!(sync(&mut a, &da), vec![]);

    // The link survives a restart; a saved link with another service
    // does not count.
    let saved = a.state_json();
    let again = SyncEngine::with_client(client(provider), Some(&saved));
    assert!(again.is_linked());
    let other = SyncEngine::new("dropbox-key", Some(&saved));
    assert!(!other.is_linked());
}

/// Settings Sync with the same server: settings travel and are no
/// documents.
fn settings_scenario(server: Rc<RefCell<Server>>) {
    let (mut a, da) = linked(&server, 1);
    let (mut b, db) = linked(&server, 2);
    let setting = |name: &str, bytes: &[u8]| Action::Setting {
        name: name.into(),
        bytes: bytes.to_vec(),
    };
    a.set_setting("config.xml", b"<a/>".to_vec());
    a.set_setting("themes/Dark.xml", b"dark".to_vec());
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(a.status().pending, 0);

    b.set_setting("config.xml", b"<b/>".to_vec());
    b.set_setting("themes/Dark.xml", b"dark".to_vec());
    assert_eq!(sync(&mut b, &db), vec![setting("config.xml", b"<a/>")]);
    assert_eq!(sync(&mut b, &db), vec![]);

    b.set_setting("themes/Dark.xml", b"darker".to_vec());
    assert_eq!(sync(&mut b, &db), vec![]);
    assert_eq!(
        sync(&mut a, &da),
        vec![setting("themes/Dark.xml", b"darker")]
    );
    assert_eq!(sync(&mut a, &da), vec![]);
    assert_eq!(sync(&mut b, &db), vec![]);
}

#[test]
fn settings_with_google_drive() {
    settings_scenario(Server::new(Provider::GoogleDrive));
}

#[test]
fn settings_with_onedrive() {
    settings_scenario(Server::new(Provider::OneDrive));
    let server = Server::new(Provider::OneDrive);
    server.borrow_mut().no_delta = true;
    settings_scenario(server);
}

#[test]
fn google_drive() {
    let server = Server::new(Provider::GoogleDrive);
    scenario(server.clone());
    // Everything lives in the application data folder.
    assert!(server.borrow().count("spaces=appDataFolder") > 0);
}

#[test]
fn google_drive_link_asks_for_the_app_data_folder() {
    let server = Server::new(Provider::GoogleDrive);
    let device = Device {
        server,
        seed: Cell::new(3),
        folders: None,
    };
    let mut engine = SyncEngine::with_client(client(Provider::GoogleDrive), None);
    let url = engine.begin_authorize(&device, Some("https://www.notepadex.com/app/"));
    assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?client_id=client-id&"));
    assert!(url.contains("scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fdrive.appdata"));
    assert!(url.contains("access_type=offline"));
    assert!(url.contains("code_challenge_method=S256"));
    assert!(!url.contains("client-secret"));
}

#[test]
fn onedrive_with_delta() {
    let server = Server::new(Provider::OneDrive);
    scenario(server.clone());
    assert!(server.borrow().count("graph.test/delta") > 0);
}

#[test]
fn onedrive_without_delta() {
    let server = Server::new(Provider::OneDrive);
    server.borrow_mut().no_delta = true;
    scenario(server.clone());
    assert!(server.borrow().count(":/children") > 0);
}

#[test]
fn onedrive_link_asks_for_the_app_folder() {
    let server = Server::new(Provider::OneDrive);
    let device = Device {
        server,
        seed: Cell::new(3),
        folders: None,
    };
    let mut engine = SyncEngine::with_client(client(Provider::OneDrive), None);
    let url = engine.begin_authorize(&device, Some("http://127.0.0.1:48735/"));
    assert!(url.starts_with(
        "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=client-id&"
    ));
    assert!(url.contains("scope=Files.ReadWrite.AppFolder%20offline_access"));
}

#[test]
fn onedrive_hash_is_quick_xor() {
    assert_eq!(
        Provider::OneDrive.content_hash(b""),
        "AAAAAAAAAAAAAAAAAAAAAAAAAAA="
    );
    assert_eq!(
        Provider::GoogleDrive.content_hash(b"abc"),
        content_hash(b"abc")
    );
}

#[test]
fn switching_service_drops_the_link() {
    let server = Server::new(Provider::OneDrive);
    let (mut a, da) = linked(&server, 1);
    a.open(&da, "x.txt", b"x".to_vec());
    block_on(a.set_client(&da, client(Provider::GoogleDrive)));
    assert!(!a.is_linked());
    assert_eq!(a.provider(), Provider::GoogleDrive);
    assert_eq!(a.status().documents, 0);
}

/// A synced folder on two devices: nested files, a change, a deletion, and
/// the folder leaving the cloud.
#[cfg(feature = "host")]
fn folders_scenario(server: Rc<RefCell<Server>>, name: &str) {
    use nex_sync::{host::DiskFolders, LocalFolder};
    let dir = std::env::temp_dir().join(format!("nex-folders-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let device = |pc: &str, seed: u64| {
        let (mut engine, mut device) = linked(&server, seed);
        let root = dir.join(pc).join("files");
        std::fs::create_dir_all(&root).unwrap();
        device.folders = Some(Box::new(DiskFolders::new(dir.join(pc).join("config"))));
        let folder = LocalFolder {
            id: "00000000000000aa".into(),
            name: "Notes".into(),
            root: root.to_string_lossy().into_owned(),
            since: 1,
        };
        engine.set_folders(vec![folder], pc);
        (engine, device, root)
    };
    let (mut a, da, ra) = device("a", 1);
    let (mut b, db, rb) = device("b", 2);
    let deep = "1/2/3/4/5/6/7/8/9/10";
    std::fs::create_dir_all(ra.join(deep)).unwrap();
    std::fs::write(ra.join(deep).join("Deep #1.txt"), "deep").unwrap();
    std::fs::write(ra.join("x.txt"), "x").unwrap();
    sync(&mut a, &da);
    sync(&mut b, &db);
    let read = |root: &std::path::Path, path: &str| std::fs::read_to_string(root.join(path)).ok();
    let deep = format!("{deep}/Deep #1.txt");
    assert_eq!(read(&rb, &deep).as_deref(), Some("deep"));
    assert_eq!(read(&rb, "x.txt").as_deref(), Some("x"));

    // Nothing changes by itself.
    for _ in 0..2 {
        assert!(sync(&mut a, &da).is_empty());
        assert!(sync(&mut b, &db).is_empty());
    }
    server.borrow_mut().clock += 200_000;
    std::fs::write(rb.join(&deep), "deeper").unwrap();
    std::fs::remove_file(rb.join("x.txt")).unwrap();
    sync(&mut b, &db);
    sync(&mut a, &da);
    assert_eq!(read(&ra, &deep).as_deref(), Some("deeper"));
    assert_eq!(read(&ra, "x.txt"), None);
    let folders = a.folders();
    assert_eq!((folders[0].name.as_str(), folders[0].files), ("Notes", 1));

    b.remove_folder("00000000000000aa");
    sync(&mut b, &db);
    assert!(server.borrow().contents().is_empty());
    assert_eq!(sync(&mut a, &da).len(), 1);
    assert_eq!(read(&ra, &deep).as_deref(), Some("deeper"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "host")]
#[test]
fn folders_with_google_drive() {
    folders_scenario(Server::new(Provider::GoogleDrive), "drive");
}

#[cfg(feature = "host")]
#[test]
fn folders_with_onedrive() {
    folders_scenario(Server::new(Provider::OneDrive), "onedrive");
    let server = Server::new(Provider::OneDrive);
    server.borrow_mut().no_delta = true;
    folders_scenario(server, "onedrive-walk");
}

#[test]
fn a_full_google_drive_is_listed_only_when_it_changed() {
    let server = Server::new(Provider::GoogleDrive);
    let (mut a, da) = linked(&server, 1);
    let (mut b, db) = linked(&server, 2);
    for i in 0..210 {
        a.open(&da, &format!("{i}.txt"), i.to_string().into_bytes());
    }
    sync(&mut a, &da);
    sync(&mut a, &da);
    sync(&mut a, &da);
    let listings = || server.borrow().count("drive/v3/files?spaces");
    let before = listings();
    sync(&mut a, &da);
    sync(&mut a, &da);
    assert_eq!(listings(), before);
    // Another device's change is seen at once.
    sync(&mut b, &db);
    let id = b.open(&db, "new.txt", b"new".to_vec());
    sync(&mut b, &db);
    let actions = sync(&mut a, &da);
    assert!(matches!(&actions[..], [Action::Open { id: i, .. }] if *i == id));
    b.close(&id);
    sync(&mut b, &db);
    assert_eq!(sync(&mut a, &da), [Action::Close { id }]);
}
