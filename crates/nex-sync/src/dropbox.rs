//! The few calls of the Dropbox HTTP API that the engine uses.

use crate::auth::retry_after;
use crate::platform::{HttpRequest, HttpResponse, Platform, SyncError};
use crate::store::{Entry, FileMeta, Page, WriteMode};
use serde::Deserialize;
use serde_json::{json, Value};

const API: &str = "https://api.dropboxapi.com/2";
const NOTIFY: &str = "https://notify.dropboxapi.com/2";
const CONTENT: &str = "https://content.dropboxapi.com/2";

/// JSON for the `Dropbox-API-Arg` header: HTTP headers carry ASCII only, so
/// every other character becomes a `\uXXXX` escape.
pub(crate) fn header_json(value: &Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars() {
        if c.is_ascii() && c != '\x7f' {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

fn fail(response: &HttpResponse) -> SyncError {
    let text = String::from_utf8_lossy(&response.body).into_owned();
    match response.status {
        401 => SyncError::Auth(text),
        429 => SyncError::RateLimited(retry_after(response)),
        status => {
            let summary = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.get("error_summary")?.as_str().map(str::to_owned))
                .unwrap_or(text);
            SyncError::Api { status, summary }
        }
    }
}

fn parse<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, SyncError> {
    serde_json::from_slice(bytes).map_err(|e| SyncError::Api {
        status: 200,
        summary: format!("unreadable response: {e}"),
    })
}

async fn rpc<P: Platform>(
    platform: &P,
    token: &str,
    endpoint: &str,
    args: Value,
) -> Result<Value, SyncError> {
    let response = platform
        .http(HttpRequest {
            method: "POST",
            url: format!("{API}{endpoint}"),
            headers: vec![
                ("Authorization".into(), format!("Bearer {token}")),
                ("Content-Type".into(), "application/json".into()),
            ],
            body: args.to_string().into_bytes(),
        })
        .await
        .map_err(SyncError::Network)?;
    if response.status != 200 {
        return Err(fail(&response));
    }
    parse(&response.body)
}

fn page(value: Value) -> Result<Page, SyncError> {
    let mut entries = Vec::new();
    for e in value["entries"].as_array().into_iter().flatten() {
        match e[".tag"].as_str() {
            Some("file") => {
                if let Ok(meta) = serde_json::from_value::<FileMeta>(e.clone()) {
                    entries.push(Entry::File(meta));
                }
            }
            Some("deleted") => {
                if let Some(path) = e["path_lower"].as_str() {
                    entries.push(Entry::Deleted(path.to_owned()));
                }
            }
            _ => {}
        }
    }
    let cursor = value["cursor"].as_str().unwrap_or_default().to_owned();
    if cursor.is_empty() {
        return Err(SyncError::Api {
            status: 200,
            summary: "list_folder sent no cursor".into(),
        });
    }
    Ok(Page {
        entries,
        cursor,
        has_more: value["has_more"].as_bool().unwrap_or(false),
    })
}

/// Lists the whole app folder, or what changed since `cursor`.
pub(crate) async fn list<P: Platform>(
    platform: &P,
    token: &str,
    cursor: Option<&str>,
) -> Result<Page, SyncError> {
    let value = match cursor {
        Some(cursor) => {
            rpc(
                platform,
                token,
                "/files/list_folder/continue",
                json!({ "cursor": cursor }),
            )
            .await?
        }
        None => {
            rpc(
                platform,
                token,
                "/files/list_folder",
                json!({ "path": "", "recursive": true, "include_deleted": false }),
            )
            .await?
        }
    };
    page(value)
}

/// How long Dropbox holds a [`watch_request`] without a change, in
/// seconds; it adds up to 90 more at random.
const WATCH_SECONDS: u64 = 60;

/// What a [`watch_request`] was answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watched {
    /// Something changed: sync now.
    pub changed: bool,
    /// Seconds to wait before asking again.
    pub wait: u64,
}

impl Watched {
    /// Seconds to rest before the next request: at least one when nothing
    /// changed, in case something between here and Dropbox answers at once.
    pub fn pause(&self) -> u64 {
        self.wait.max(u64::from(!self.changed))
    }
}

/// The long poll: answered when something changed after `cursor`. It
/// carries no token, only the cursor.
pub(crate) fn watch_request(cursor: &str) -> HttpRequest {
    HttpRequest {
        method: "POST",
        url: format!("{NOTIFY}/files/list_folder/longpoll"),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: json!({ "cursor": cursor, "timeout": WATCH_SECONDS })
            .to_string()
            .into_bytes(),
    }
}

pub(crate) fn parse_watch(response: &HttpResponse) -> Watched {
    match response.status {
        200 => {
            let value = serde_json::from_slice::<Value>(&response.body).unwrap_or_default();
            match value["changes"].as_bool() {
                Some(changed) => Watched {
                    changed,
                    wait: value["backoff"].as_u64().unwrap_or(0),
                },
                None => Watched {
                    changed: false,
                    wait: 60,
                },
            }
        }
        429 => Watched {
            changed: false,
            wait: retry_after(response).max(5),
        },
        // A cursor that Dropbox dropped, among others: the timer's next
        // round gets a new one.
        _ => Watched {
            changed: false,
            wait: 60,
        },
    }
}

pub(crate) async fn upload<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
    mode: WriteMode<'_>,
    bytes: &[u8],
) -> Result<FileMeta, SyncError> {
    let mode = match mode {
        WriteMode::Create => json!("add"),
        WriteMode::Overwrite => json!("overwrite"),
        WriteMode::Update(rev) => json!({ ".tag": "update", "update": rev }),
    };
    let arg = json!({ "path": path, "mode": mode, "autorename": false, "mute": true });
    let response = platform
        .http(HttpRequest {
            method: "POST",
            url: format!("{CONTENT}/files/upload"),
            headers: vec![
                ("Authorization".into(), format!("Bearer {token}")),
                ("Content-Type".into(), "application/octet-stream".into()),
                ("Dropbox-API-Arg".into(), header_json(&arg)),
            ],
            body: bytes.to_vec(),
        })
        .await
        .map_err(SyncError::Network)?;
    if response.status != 200 {
        return Err(fail(&response));
    }
    parse(&response.body)
}

pub(crate) async fn download<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
) -> Result<(FileMeta, Vec<u8>), SyncError> {
    let response = platform
        .http(download_request(token, path))
        .await
        .map_err(SyncError::Network)?;
    downloaded(response)
}

pub(crate) fn download_request(token: &str, path: &str) -> HttpRequest {
    HttpRequest {
        method: "POST",
        url: format!("{CONTENT}/files/download"),
        headers: vec![
            ("Authorization".into(), format!("Bearer {token}")),
            (
                "Dropbox-API-Arg".into(),
                header_json(&json!({ "path": path })),
            ),
        ],
        body: Vec::new(),
    }
}

/// The answer to a [`download_request`].
pub(crate) fn downloaded(response: HttpResponse) -> Result<(FileMeta, Vec<u8>), SyncError> {
    if response.status != 200 {
        return Err(fail(&response));
    }
    let meta = response
        .header("Dropbox-API-Result")
        .ok_or_else(|| SyncError::Api {
            status: 200,
            summary: "download sent no metadata".into(),
        })?;
    let meta = parse(meta.as_bytes())?;
    Ok((meta, response.body))
}

/// Deletes a file or a folder. Something that is already gone is fine.
pub(crate) async fn delete<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
) -> Result<(), SyncError> {
    match rpc(platform, token, "/files/delete_v2", json!({ "path": path })).await {
        Err(e) if e.is_conflict("not_found") => Ok(()),
        other => other.map(|_| ()),
    }
}

/// Deletes a file if it still has this revision.
pub(crate) async fn delete_revision<P: Platform>(
    platform: &P,
    token: &str,
    path: &str,
    rev: &str,
) -> Result<(), SyncError> {
    let args = json!({ "path": path, "parent_rev": rev });
    match rpc(platform, token, "/files/delete_v2", args).await {
        Err(e) if e.is_conflict("not_found") => Ok(()),
        other => other.map(|_| ()),
    }
}

pub(crate) async fn rename<P: Platform>(
    platform: &P,
    token: &str,
    from: &str,
    to: &str,
) -> Result<FileMeta, SyncError> {
    let value = rpc(
        platform,
        token,
        "/files/move_v2",
        json!({ "from_path": from, "to_path": to, "autorename": false }),
    )
    .await?;
    serde_json::from_value(value["metadata"].clone()).map_err(|e| SyncError::Api {
        status: 200,
        summary: format!("unreadable move result: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_json_is_ascii() {
        let s = header_json(&json!({ "path": "/a/žluťoučký 😀.txt" }));
        assert!(s.is_ascii());
        assert!(s.contains("\\u017elu\\u0165ou\\u010dk\\u00fd \\ud83d\\ude00.txt"));
        let back: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(back["path"], "/a/žluťoučký 😀.txt");
    }
}
