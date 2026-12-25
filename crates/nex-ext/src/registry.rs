//! The extension registry that zedex and Zed share (`https://api.zed.dev`):
//! search it and download from it. The functions that do so block: call
//! them off the UI thread. The web app sends the requests itself.

use crate::manifest::Provides;
use serde::Deserialize;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;

/// The registry. `NOTEPADEX_EXTENSIONS_API` overrides it (for tests and
/// mirrors).
pub fn api_url() -> String {
    std::env::var("NOTEPADEX_EXTENSIONS_API")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://api.zed.dev".to_string())
}

/// The range of the extension Wasm API that is asked for: that of the
/// zedex extension host (`wasm_api_version_range`), so the builds that are
/// downloaded now run once NotepadEX hosts extension code.
pub const MIN_WASM_API: &str = "0.0.1";
pub const MAX_WASM_API: &str = "0.8.0";

/// One extension of the registry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub repository: String,
    #[serde(default)]
    pub schema_version: Option<i32>,
    #[serde(default)]
    pub wasm_api_version: Option<String>,
    #[serde(default)]
    provides: Vec<String>,
    #[serde(default)]
    pub download_count: u64,
}

impl Entry {
    pub fn provides(&self) -> Vec<Provides> {
        self.provides
            .iter()
            .filter_map(|p| Provides::from_api_name(p))
            .collect()
    }
}

#[derive(Deserialize)]
struct Response {
    data: Vec<Entry>,
}

/// `text` as the value of a query parameter.
fn quoted(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// The address that lists extensions; an empty `filter` lists the most
/// downloaded.
pub fn search_url(filter: &str, provides: Option<Provides>) -> String {
    let mut url = format!(
        "{}/extensions?max_schema_version={}",
        api_url(),
        crate::SCHEMA_VERSION
    );
    if !filter.trim().is_empty() {
        url.push_str(&format!("&filter={}", quoted(filter.trim())));
    }
    if let Some(p) = provides {
        url.push_str(&format!("&provides={}", quoted(p.api_name())));
    }
    url
}

/// The answer to [`search_url`].
pub fn parse_search(text: &str) -> Result<Vec<Entry>, String> {
    let resp: Response = serde_json::from_str(text).map_err(|e| e.to_string())?;
    Ok(resp.data)
}

/// The address of the newest compatible build of an extension.
pub fn download_url(id: &str) -> Result<String, String> {
    crate::store::check_id(id)?;
    Ok(format!(
        "{}/extensions/{id}/download?min_schema_version=0&max_schema_version={}\
         &min_wasm_api_version={MIN_WASM_API}&max_wasm_api_version={MAX_WASM_API}",
        api_url(),
        crate::SCHEMA_VERSION
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent(concat!("NotepadEX/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Searches the registry; an empty `filter` lists the most downloaded.
#[cfg(not(target_arch = "wasm32"))]
pub fn search(filter: &str, provides: Option<Provides>) -> Result<Vec<Entry>, String> {
    let text = agent()
        .get(&search_url(filter, provides))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    parse_search(&text)
}

/// The most that is downloaded for an extension.
#[cfg(not(target_arch = "wasm32"))]
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// The `.tar.gz` of the newest compatible build of an extension, for
/// [`crate::Store::prepare`].
#[cfg(not(target_arch = "wasm32"))]
pub fn download(id: &str) -> Result<Vec<u8>, String> {
    let resp = agent()
        .get(&download_url(id)?)
        .call()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("the extension is too large".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert!(search_url("c# é", Some(Provides::IconThemes)).ends_with(
            "/extensions?max_schema_version=1&filter=c%23%20%C3%A9&provides=icon-themes"
        ));
        assert!(download_url("dracula")
            .unwrap()
            .contains("/extensions/dracula/download?min_schema_version=0&"));
        assert!(download_url("../x").is_err());
    }
}
