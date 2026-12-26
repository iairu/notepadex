//! The few calls of the Microsoft Graph API that the engine uses for
//! OneDrive.
//!
//! The documents live in the app folder (`special/approot`, shown as
//! `Apps/<app name>` in OneDrive), with the same layout as in Dropbox.
//! Graph addresses items by path, so every call but the listing works as
//! it does for Dropbox. The listing follows changes with `delta`, which
//! reports items by id: the folders are kept to turn ids into paths. Work
//! and school accounts may refuse `delta` on a folder other than the root;
//! then the folder is listed in full every round and compared with the
//! previous listing.

use crate::auth::{percent_encode, retry_after};
use crate::platform::{HttpRequest, HttpResponse, Platform, SyncError};
use crate::quickxor::quick_xor_hash;
use crate::store::{conflict, not_found, Entry, FileMeta, WriteMode};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const ROOT: &str = "https://graph.microsoft.com/v1.0/me/drive/special/approot";

/// Folders inside folders that are followed: those of synced folders can
/// be nested deeply.
const MAX_DEPTH: usize = 64;

/// What the listing remembers between rounds.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The id of the app folder.
    root: Option<String>,
    /// Every item below it, by id.
    nodes: HashMap<String, Node>,
    /// Where the next `delta` round starts.
    delta: Option<String>,
    /// `delta` is refused: the folder is listed in full instead.
    walk: bool,
    /// When walking: the lowercase paths of the previous listing.
    walked: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct Node {
    name: String,
    parent: Option<String>,
    /// A file's metadata, with `path_display` left empty.
    file: Option<FileMeta>,
}

impl State {
    fn path(&self, id: &str) -> Option<String> {
        let root = self.root.as_deref()?;
        let mut names = Vec::new();
        let mut at = id;
        while at != root {
            let node = self.nodes.get(at)?;
            names.push(node.name.as_str());
            at = node.parent.as_deref()?;
            if names.len() > MAX_DEPTH {
                return None;
            }
        }
        names.reverse();
        Some(format!("/{}", names.join("/")))
    }

    fn file_meta(&self, id: &str) -> Option<FileMeta> {
        let meta = self.nodes.get(id)?.file.clone()?;
        let path = self.path(id)?;
        Some(FileMeta {
            path_lower: path.to_lowercase(),
            path_display: path,
            ..meta
        })
    }

    fn files(&self) -> BTreeMap<String, FileMeta> {
        self.nodes
            .keys()
            .filter_map(|id| self.file_meta(id))
            .map(|m| (m.path_lower.clone(), m))
            .collect()
    }
}

fn fail(response: &HttpResponse) -> SyncError {
    let text = String::from_utf8_lossy(&response.body).into_owned();
    match response.status {
        401 => SyncError::Auth(text),
        429 => SyncError::RateLimited(retry_after(response)),
        503 if response.header("Retry-After").is_some() => {
            SyncError::RateLimited(retry_after(response))
        }
        status => {
            let summary = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    let e = &v["error"];
                    Some(format!(
                        "{}: {}",
                        e["code"].as_str()?,
                        e["message"].as_str().unwrap_or_default()
                    ))
                })
                .unwrap_or(text);
            SyncError::Api { status, summary }
        }
    }
}

fn parse(bytes: &[u8]) -> Result<Value, SyncError> {
    serde_json::from_slice(bytes).map_err(|e| SyncError::Api {
        status: 200,
        summary: format!("unreadable response: {e}"),
    })
}

/// `{ROOT}:/a/b c:` for the path `/a/b c`.
fn item_url(path: &str) -> String {
    let segments: Vec<String> = path
        .trim_start_matches('/')
        .split('/')
        .map(percent_encode)
        .collect();
    format!("{ROOT}:/{}:", segments.join("/"))
}

/// The metadata of a file item (no path).
fn file_meta(item: &Value) -> Option<FileMeta> {
    item.get("file")?;
    Some(FileMeta {
        path_display: String::new(),
        path_lower: String::new(),
        rev: item["eTag"].as_str()?.to_owned(),
        content_hash: item["file"]["hashes"]["quickXorHash"]
            .as_str()
            .map(str::to_owned)
            // Not computed yet: unknown content, downloaded when needed.
            .unwrap_or_else(|| format!("etag:{}", item["eTag"].as_str().unwrap_or_default())),
        size: item["size"].as_u64().unwrap_or(0),
    })
}

fn with_path(meta: FileMeta, path: String) -> FileMeta {
    FileMeta {
        path_lower: path.to_lowercase(),
        path_display: path,
        ..meta
    }
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

async fn get<P: Platform>(platform: &P, token: &str, url: &str) -> Result<HttpResponse, SyncError> {
    platform
        .http(HttpRequest {
            method: "GET",
            url: url.to_owned(),
            headers: vec![("Authorization".into(), format!("Bearer {token}"))],
            body: Vec::new(),
        })
        .await
        .map_err(SyncError::Network)
}

async fn get_json<P: Platform>(platform: &P, token: &str, url: &str) -> Result<Value, SyncError> {
    let response = get(platform, token, url).await?;
    if response.status != 200 {
        return Err(fail(&response));
    }
    parse(&response.body)
}

/// What changed in the app folder since the previous call; everything
/// when `fresh`.
pub(crate) async fn list<P: Platform>(
    platform: &P,
    token: &str,
    state: &mut State,
    fresh: bool,
) -> Result<Vec<Entry>, SyncError> {
    if fresh {
        let walk = state.walk;
        *state = State {
            walk,
            ..State::default()
        };
    }
    if !state.walk {
        match delta(platform, token, state).await {
            // The changes are too old to follow: start over, and compare
            // with what was known.
            Err(SyncError::Api { status: 410, .. }) => {
                let before = state.files();
                state.nodes.clear();
                state.delta = None;
                let mut entries = delta(platform, token, state).await?;
                let after = state.files();
                entries.splice(
                    0..0,
                    before
                        .keys()
                        .filter(|p| !after.contains_key(*p))
                        .map(|p| Entry::Deleted(p.clone())),
                );
                return Ok(entries);
            }
            Err(SyncError::Api { status, .. })
                if state.delta.is_none() && matches!(status, 400 | 403 | 404 | 405 | 501) =>
            {
                state.walk = true;
            }
            other => return other,
        }
    }
    walk(platform, token, state, fresh).await
}

async fn delta<P: Platform>(
    platform: &P,
    token: &str,
    state: &mut State,
) -> Result<Vec<Entry>, SyncError> {
    if state.root.is_none() {
        let root = get_json(platform, token, &format!("{ROOT}?$select=id")).await?;
        state.root = root["id"].as_str().map(str::to_owned);
        if state.root.is_none() {
            return Err(SyncError::Api {
                status: 200,
                summary: "OneDrive sent no app folder".into(),
            });
        }
    }
    let mut url = state
        .delta
        .clone()
        .unwrap_or_else(|| format!("{ROOT}/delta"));
    let mut items = Vec::new();
    let next = loop {
        let response = get(platform, token, &url).await?;
        if response.status != 200 {
            return Err(fail(&response));
        }
        let mut page = parse(&response.body)?;
        if let Some(Value::Array(values)) = page.get_mut("value").map(Value::take) {
            items.extend(values);
        }
        if let Some(link) = page["@odata.nextLink"].as_str() {
            url = link.to_owned();
        } else if let Some(link) = page["@odata.deltaLink"].as_str() {
            break link.to_owned();
        } else {
            return Err(SyncError::Api {
                status: 200,
                summary: "delta sent no link".into(),
            });
        };
    };
    let root = state.root.clone().unwrap_or_default();
    let mut entries = Vec::new();
    // Items that are gone, or moved: their old paths, while the folders
    // that make them are still known.
    for item in &items {
        let Some(id) = item["id"].as_str() else {
            continue;
        };
        if id == root {
            continue;
        }
        let Some(old) = state.path(id) else { continue };
        let moved = || {
            let node = state.nodes.get(id)?;
            let parent = item["parentReference"]["id"].as_str()?;
            let name = item["name"].as_str()?;
            Some(node.name != name || node.parent.as_deref() != Some(parent))
        };
        if item.get("deleted").is_some() || moved() == Some(true) {
            entries.push(Entry::Deleted(old.to_lowercase()));
        }
    }
    let mut changed = Vec::new();
    let mut gone = Vec::new();
    for item in &items {
        let Some(id) = item["id"].as_str() else {
            continue;
        };
        if id == root {
            continue;
        }
        if item.get("deleted").is_some() {
            gone.push(id.to_owned());
            continue;
        }
        let Some(name) = item["name"].as_str() else {
            continue;
        };
        state.nodes.insert(
            id.to_owned(),
            Node {
                name: name.to_owned(),
                parent: item["parentReference"]["id"].as_str().map(str::to_owned),
                file: file_meta(item),
            },
        );
        changed.push(id.to_owned());
    }
    for id in &gone {
        state.nodes.remove(id);
    }
    if !gone.is_empty() {
        // What was inside a deleted folder is gone with it.
        let orphans: Vec<String> = state
            .nodes
            .keys()
            .filter(|id| state.path(id).is_none())
            .cloned()
            .collect();
        for id in orphans {
            state.nodes.remove(&id);
        }
    }
    entries.extend(
        changed
            .iter()
            .filter_map(|id| state.file_meta(id))
            .map(Entry::File),
    );
    state.delta = Some(next);
    Ok(entries)
}

/// The children of a folder (`""` for the app folder).
async fn children<P: Platform>(
    platform: &P,
    token: &str,
    folder: &str,
) -> Result<Vec<Value>, SyncError> {
    let mut url = if folder.is_empty() {
        format!("{ROOT}/children")
    } else {
        format!("{}/children", item_url(folder))
    };
    let mut out = Vec::new();
    loop {
        let response = get(platform, token, &url).await?;
        match response.status {
            200 => {}
            // Gone meanwhile.
            404 if !folder.is_empty() => return Ok(out),
            _ => return Err(fail(&response)),
        }
        let mut page = parse(&response.body)?;
        if let Some(Value::Array(values)) = page.get_mut("value").map(Value::take) {
            out.extend(values);
        }
        match page["@odata.nextLink"].as_str() {
            Some(link) => url = link.to_owned(),
            None => return Ok(out),
        }
    }
}

/// Lists the whole folder: documents one level down, session manifests
/// and settings files two levels down, synced folders and encrypted files
/// all the way.
async fn walk<P: Platform>(
    platform: &P,
    token: &str,
    state: &mut State,
    fresh: bool,
) -> Result<Vec<Entry>, SyncError> {
    let mut files = Vec::new();
    let mut folders = vec![(String::new(), 0usize)];
    while let Some((folder, depth)) = folders.pop() {
        for item in children(platform, token, &folder).await? {
            let Some(name) = item["name"].as_str() else {
                continue;
            };
            let path = format!("{folder}/{name}");
            if item.get("folder").is_some() {
                let deeper = folder.eq_ignore_ascii_case("/sessions")
                    || folder.eq_ignore_ascii_case("/settings");
                let below = |top: &str| {
                    path.get(..top.len())
                        .is_some_and(|p| p.eq_ignore_ascii_case(top))
                };
                let synced = below("/folders/") || below("/encrypted/");
                if depth == 0 || (depth == 1 && deeper) || (synced && depth < MAX_DEPTH) {
                    folders.push((path, depth + 1));
                }
            } else if let Some(meta) = file_meta(&item) {
                if depth > 0 {
                    files.push(with_path(meta, path));
                }
            }
        }
    }
    let now: BTreeSet<String> = files.iter().map(|f| f.path_lower.clone()).collect();
    let mut entries: Vec<Entry> = if fresh {
        Vec::new()
    } else {
        state
            .walked
            .difference(&now)
            .map(|p| Entry::Deleted(p.clone()))
            .collect()
    };
    entries.extend(files.into_iter().map(Entry::File));
    state.walked = now;
    Ok(entries)
}

pub(crate) async fn upload<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
    mode: WriteMode<'_>,
    bytes: &[u8],
) -> Result<FileMeta, SyncError> {
    let mut headers = vec![
        ("Authorization".into(), format!("Bearer {token}")),
        ("Content-Type".into(), "application/octet-stream".into()),
    ];
    let mut url = format!("{}/content", item_url(path));
    match mode {
        WriteMode::Update(etag) => headers.push(("If-Match".into(), etag.to_owned())),
        WriteMode::Overwrite => url.push_str("?@microsoft.graph.conflictBehavior=replace"),
        WriteMode::Create => url.push_str("?@microsoft.graph.conflictBehavior=fail"),
    }
    let response = platform
        .http(HttpRequest {
            method: "PUT",
            url,
            headers,
            body: bytes.to_vec(),
        })
        .await
        .map_err(SyncError::Network)?;
    match response.status {
        200 | 201 => {}
        // Changed (or deleted) by someone else since `if_match`.
        412 | 409 => return Err(conflict()),
        404 if matches!(mode, WriteMode::Update(_)) => return Err(conflict()),
        _ => return Err(fail(&response)),
    }
    let item = parse(&response.body)?;
    let meta = file_meta(&item).ok_or_else(|| SyncError::Api {
        status: 200,
        summary: "OneDrive sent no file".into(),
    })?;
    let name = item["name"].as_str().unwrap_or_default();
    let path = format!("{}/{name}", parent_of(path));
    Ok(with_path(
        FileMeta {
            // The hash of what was sent, which OneDrive may not have
            // computed yet.
            content_hash: quick_xor_hash(bytes),
            ..meta
        },
        path,
    ))
}

pub(crate) async fn download<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
) -> Result<(FileMeta, Vec<u8>), SyncError> {
    let response = get(platform, token, &item_url(path)).await?;
    match response.status {
        200 => {}
        404 => return Err(not_found()),
        _ => return Err(fail(&response)),
    }
    let item = parse(&response.body)?;
    let meta = file_meta(&item).ok_or_else(not_found)?;
    let name = item["name"].as_str().unwrap_or_default();
    let path = format!("{}/{name}", parent_of(path));
    // The address of the content needs no token (and must get none: it is
    // on another host).
    let Some(url) = item["@microsoft.graph.downloadUrl"].as_str() else {
        return Err(SyncError::Api {
            status: 200,
            summary: "OneDrive sent no download address".into(),
        });
    };
    let content = platform
        .http(HttpRequest {
            method: "GET",
            url: url.to_owned(),
            headers: Vec::new(),
            body: Vec::new(),
        })
        .await
        .map_err(SyncError::Network)?;
    match content.status {
        200 => {}
        404 => return Err(not_found()),
        _ => return Err(fail(&content)),
    }
    let meta = FileMeta {
        // The hash of the bytes received, whatever the metadata says.
        content_hash: quick_xor_hash(&content.body),
        ..meta
    };
    Ok((with_path(meta, path), content.body))
}

/// Deletes a file or a folder. Something that is already gone is fine.
pub(crate) async fn delete<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
) -> Result<(), SyncError> {
    delete_if(platform, token, path, None).await
}

/// Deletes a file if it still has this revision.
pub(crate) async fn delete_revision<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
    etag: &str,
) -> Result<(), SyncError> {
    delete_if(platform, token, path, Some(etag)).await
}

async fn delete_if<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
    etag: Option<&str>,
) -> Result<(), SyncError> {
    let mut headers = vec![("Authorization".into(), format!("Bearer {token}"))];
    if let Some(etag) = etag {
        headers.push(("If-Match".into(), etag.to_owned()));
    }
    let response = platform
        .http(HttpRequest {
            method: "DELETE",
            url: item_url(path),
            headers,
            body: Vec::new(),
        })
        .await
        .map_err(SyncError::Network)?;
    match response.status {
        200 | 204 | 404 => Ok(()),
        412 => Err(conflict()),
        _ => Err(fail(&response)),
    }
}

/// Renames a file within its folder.
pub(crate) async fn rename<P: Platform>(
    platform: &P,
    token: &str,
    from: &str,
    to: &str,
) -> Result<FileMeta, SyncError> {
    if !parent_of(from).eq_ignore_ascii_case(parent_of(to)) {
        return Err(SyncError::Api {
            status: 400,
            summary: "a move to another folder".into(),
        });
    }
    let name = to.rsplit('/').next().unwrap_or_default();
    let response = platform
        .http(HttpRequest {
            method: "PATCH",
            url: item_url(from),
            headers: vec![
                ("Authorization".into(), format!("Bearer {token}")),
                ("Content-Type".into(), "application/json".into()),
            ],
            body: json!({ "name": name }).to_string().into_bytes(),
        })
        .await
        .map_err(SyncError::Network)?;
    match response.status {
        200 => {}
        404 => return Err(not_found()),
        _ => return Err(fail(&response)),
    }
    let item = parse(&response.body)?;
    let meta = file_meta(&item).ok_or_else(not_found)?;
    let name = item["name"].as_str().unwrap_or(name);
    Ok(with_path(meta, format!("{}/{name}", parent_of(from))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_addresses() {
        assert_eq!(
            item_url("/00ff/a b#.txt"),
            format!("{ROOT}:/00ff/a%20b%23.txt:")
        );
        assert_eq!(parent_of("/00ff/a.txt"), "/00ff");
    }

    #[test]
    fn ids_become_paths() {
        let mut state = State {
            root: Some("R".into()),
            ..State::default()
        };
        let node = |name: &str, parent: &str, file: bool| Node {
            name: name.into(),
            parent: Some(parent.into()),
            file: file.then(|| FileMeta {
                path_display: String::new(),
                path_lower: String::new(),
                rev: "e".into(),
                content_hash: "h".into(),
                size: 1,
            }),
        };
        state.nodes.insert("F".into(), node("00ff", "R", false));
        state.nodes.insert("D".into(), node("Plan.md", "F", true));
        state
            .nodes
            .insert("X".into(), node("lost.txt", "nowhere", true));
        assert_eq!(state.path("D").as_deref(), Some("/00ff/Plan.md"));
        let files = state.files();
        assert_eq!(files.len(), 1);
        assert_eq!(files["/00ff/plan.md"].path_display, "/00ff/Plan.md");
    }
}
