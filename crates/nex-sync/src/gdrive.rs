//! The few calls of the Google Drive API (v3) that the engine uses.
//!
//! The documents live in the application data folder (`appDataFolder`):
//! hidden from the user in Drive, and readable by NotepadEX alone, which
//! is what the app folder of Dropbox is. Drive knows files by id, not by
//! path, and its folder is flat here: the file of `/<id>/<name>` is named
//! `<id>/<name>` (Drive allows slashes in names), so that a path maps to a
//! name and back without any folders to keep in step.
//!
//! Drive's own checksums are not the engine's hash, so each file carries
//! that hash as an application property, written with the content.

use crate::auth::{percent_encode, retry_after};
use crate::platform::{HttpRequest, HttpResponse, Platform, SyncError};
use crate::store::{not_found, FileMeta};
use serde_json::{json, Value};

const API: &str = "https://www.googleapis.com/drive/v3/files";
const CHANGES: &str = "https://www.googleapis.com/drive/v3/changes";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
const FIELDS: &str = "id,name,version,size,appProperties,md5Checksum";
const HASH_PROPERTY: &str = "nexHash";
/// Larger files go up in two requests (a "resumable" upload).
const MULTIPART_LIMIT: usize = 5 * 1024 * 1024;

/// A file of the folder, as Drive describes it.
#[derive(Debug, Clone)]
pub(crate) struct DriveFile {
    pub id: String,
    pub meta: FileMeta,
}

fn fail(response: &HttpResponse) -> SyncError {
    let text = String::from_utf8_lossy(&response.body).into_owned();
    let value = serde_json::from_str::<Value>(&text).ok();
    let reason = value
        .as_ref()
        .and_then(|v| v["error"]["errors"][0]["reason"].as_str())
        .unwrap_or_default()
        .to_owned();
    match response.status {
        401 => SyncError::Auth(text),
        429 => SyncError::RateLimited(retry_after(response)),
        403 if reason.contains("RateLimitExceeded") || reason.contains("rateLimitExceeded") => {
            SyncError::RateLimited(retry_after(response))
        }
        status => {
            let summary = value
                .as_ref()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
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

/// The metadata of a file resource; `None` for one that is no document of
/// the engine's (a name without a leading folder).
fn meta(value: &Value) -> Option<DriveFile> {
    let id = value["id"].as_str()?.to_owned();
    let name = value["name"].as_str()?;
    let path_display = format!("/{name}");
    let content_hash = match value["appProperties"][HASH_PROPERTY].as_str() {
        Some(hash) => hash.to_owned(),
        // Written by something else: the content is unknown, and the
        // engine downloads it when it needs it.
        None => format!("md5:{}", value["md5Checksum"].as_str().unwrap_or("-")),
    };
    let size = match &value["size"] {
        Value::String(s) => s.parse().unwrap_or(0),
        v => v.as_u64().unwrap_or(0),
    };
    let rev = match &value["version"] {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    Some(DriveFile {
        id,
        meta: FileMeta {
            path_lower: path_display.to_lowercase(),
            path_display,
            rev,
            content_hash,
            size,
        },
    })
}

fn file(value: Value) -> Result<DriveFile, SyncError> {
    meta(&value).ok_or_else(|| SyncError::Api {
        status: 200,
        summary: "Drive sent no file".into(),
    })
}

async fn call<P: Platform>(
    platform: &P,
    token: &str,
    method: &'static str,
    url: String,
    content_type: Option<String>,
    body: Vec<u8>,
) -> Result<HttpResponse, SyncError> {
    let mut headers = vec![("Authorization".into(), format!("Bearer {token}"))];
    if let Some(content_type) = content_type {
        headers.push(("Content-Type".into(), content_type));
    }
    platform
        .http(HttpRequest {
            method,
            url,
            headers,
            body,
        })
        .await
        .map_err(SyncError::Network)
}

/// Every file of the application data folder.
pub(crate) async fn list<P: Platform>(
    platform: &P,
    token: &str,
) -> Result<Vec<DriveFile>, SyncError> {
    let mut files = Vec::new();
    let mut page_token: Option<String> = None;
    loop {
        let mut url = format!(
            "{API}?spaces=appDataFolder&pageSize=1000&q={}&fields={}",
            percent_encode("trashed = false"),
            percent_encode(&format!("nextPageToken,files({FIELDS})")),
        );
        if let Some(t) = &page_token {
            url.push_str("&pageToken=");
            url.push_str(&percent_encode(t));
        }
        let response = call(platform, token, "GET", url, None, Vec::new()).await?;
        if response.status != 200 {
            return Err(fail(&response));
        }
        let value = parse(&response.body)?;
        files.extend(
            value["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(meta),
        );
        match value["nextPageToken"].as_str() {
            Some(t) if !t.is_empty() => page_token = Some(t.to_owned()),
            _ => return Ok(files),
        }
    }
}

/// Where the changes made from now on begin.
pub(crate) async fn start_token<P: Platform>(
    platform: &P,
    token: &str,
) -> Result<String, SyncError> {
    let response = call(
        platform,
        token,
        "GET",
        format!("{CHANGES}/startPageToken"),
        None,
        Vec::new(),
    )
    .await?;
    if response.status != 200 {
        return Err(fail(&response));
    }
    parse(&response.body)?["startPageToken"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(not_found)
}

/// Where the next changes begin if there were none since `since`; `None`
/// when there were.
pub(crate) async fn unchanged<P: Platform>(
    platform: &P,
    token: &str,
    since: &str,
) -> Result<Option<String>, SyncError> {
    let url = format!(
        "{CHANGES}?spaces=appDataFolder&pageSize=1&pageToken={}&fields={}",
        percent_encode(since),
        percent_encode("newStartPageToken,nextPageToken,changes(fileId)"),
    );
    let response = call(platform, token, "GET", url, None, Vec::new()).await?;
    if response.status != 200 {
        return Err(fail(&response));
    }
    let value = parse(&response.body)?;
    let none = value["changes"].as_array().is_some_and(Vec::is_empty);
    Ok(value["newStartPageToken"]
        .as_str()
        .filter(|_| none)
        .map(str::to_owned))
}

/// The current state of one file; `None` when it is gone.
pub(crate) async fn get<P: Platform>(
    platform: &P,
    token: &str,
    id: &str,
) -> Result<Option<DriveFile>, SyncError> {
    let url = format!(
        "{API}/{}?fields={}",
        percent_encode(id),
        percent_encode(FIELDS)
    );
    let response = call(platform, token, "GET", url, None, Vec::new()).await?;
    match response.status {
        200 => Ok(Some(file(parse(&response.body)?)?)),
        404 => Ok(None),
        _ => Err(fail(&response)),
    }
}

/// Creates a file (`id` is `None`) or replaces the content of one. `name`
/// is the file's name without the leading slash.
pub(crate) async fn write<P: Platform>(
    platform: &P,
    token: &str,
    id: Option<&str>,
    name: &str,
    hash: &str,
    bytes: &[u8],
) -> Result<DriveFile, SyncError> {
    let mut metadata = json!({
        "name": name,
        "appProperties": { HASH_PROPERTY: hash },
    });
    let (method, target) = match id {
        Some(id) => ("PATCH", format!("{UPLOAD}/{}", percent_encode(id))),
        None => {
            metadata["parents"] = json!(["appDataFolder"]);
            ("POST", UPLOAD.to_owned())
        }
    };
    let fields = percent_encode(FIELDS);
    let response = if bytes.len() <= MULTIPART_LIMIT {
        // The boundary must not occur in the content: the content's own
        // hash cannot.
        let tag: String = hash
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(40)
            .collect();
        let boundary = format!("nex-{tag}");
        let mut body = Vec::with_capacity(bytes.len() + 512);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n\
                 --{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        call(
            platform,
            token,
            method,
            format!("{target}?uploadType=multipart&fields={fields}"),
            Some(format!("multipart/related; boundary={boundary}")),
            body,
        )
        .await?
    } else {
        let start = call(
            platform,
            token,
            method,
            format!("{target}?uploadType=resumable&fields={fields}"),
            Some("application/json; charset=UTF-8".into()),
            metadata.to_string().into_bytes(),
        )
        .await?;
        if start.status != 200 {
            return Err(fail(&start));
        }
        let Some(session) = start.header("Location").map(str::to_owned) else {
            return Err(SyncError::Api {
                status: 200,
                summary: "Drive sent no upload address".into(),
            });
        };
        call(
            platform,
            token,
            "PUT",
            session,
            Some("application/octet-stream".into()),
            bytes.to_vec(),
        )
        .await?
    };
    match response.status {
        200 | 201 => file(parse(&response.body)?),
        404 => Err(not_found()),
        _ => Err(fail(&response)),
    }
}

pub(crate) async fn download<P: Platform>(
    platform: &P,
    token: &str,
    id: &str,
) -> Result<Vec<u8>, SyncError> {
    let url = format!("{API}/{}?alt=media", percent_encode(id));
    let response = call(platform, token, "GET", url, None, Vec::new()).await?;
    match response.status {
        200 => Ok(response.body),
        404 => Err(not_found()),
        _ => Err(fail(&response)),
    }
}

/// Something that is already gone is fine.
pub(crate) async fn delete<P: Platform>(
    platform: &P,
    token: &str,
    id: &str,
) -> Result<(), SyncError> {
    let url = format!("{API}/{}", percent_encode(id));
    let response = call(platform, token, "DELETE", url, None, Vec::new()).await?;
    match response.status {
        200 | 204 | 404 => Ok(()),
        _ => Err(fail(&response)),
    }
}

pub(crate) async fn rename<P: Platform>(
    platform: &P,
    token: &str,
    id: &str,
    name: &str,
) -> Result<DriveFile, SyncError> {
    let url = format!(
        "{API}/{}?fields={}",
        percent_encode(id),
        percent_encode(FIELDS)
    );
    let body = json!({ "name": name }).to_string().into_bytes();
    let response = call(
        platform,
        token,
        "PATCH",
        url,
        Some("application/json; charset=UTF-8".into()),
        body,
    )
    .await?;
    match response.status {
        200 => file(parse(&response.body)?),
        404 => Err(not_found()),
        _ => Err(fail(&response)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_paths() {
        let f = meta(&json!({
            "id": "1x", "name": "00ff/Plan.md", "version": "12", "size": "5",
            "appProperties": { "nexHash": "abc" },
        }))
        .unwrap();
        assert_eq!(f.meta.path_display, "/00ff/Plan.md");
        assert_eq!(f.meta.path_lower, "/00ff/plan.md");
        assert_eq!(f.meta.rev, "12");
        assert_eq!(f.meta.size, 5);
        assert_eq!(f.meta.content_hash, "abc");
        let other =
            meta(&json!({ "id": "2", "name": "x", "version": 3, "md5Checksum": "m" })).unwrap();
        assert_eq!(other.meta.content_hash, "md5:m");
        assert_eq!(other.meta.rev, "3");
    }
}
