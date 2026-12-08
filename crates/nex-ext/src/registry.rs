//! The extension registry that zedex and Zed share (`https://api.zed.dev`):
//! search it and download from it. Blocking; call it off the UI thread.

use crate::manifest::Provides;
use crate::store::Store;
use serde::Deserialize;
use std::io::Read;
use std::path::PathBuf;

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

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent(concat!("NotepadEX/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Searches the registry; an empty `filter` lists the most downloaded.
pub fn search(filter: &str, provides: Option<Provides>) -> Result<Vec<Entry>, String> {
    let max_schema = crate::SCHEMA_VERSION.to_string();
    let mut req = agent()
        .get(&format!("{}/extensions", api_url()))
        .query("max_schema_version", &max_schema);
    if !filter.trim().is_empty() {
        req = req.query("filter", filter.trim());
    }
    if let Some(p) = provides {
        req = req.query("provides", p.api_name());
    }
    let text = req
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    let resp: Response = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(resp.data)
}

/// Downloads the newest compatible build of an extension and installs it
/// into `store`. Returns its id.
pub fn install(store: &mut Store, id: &str) -> Result<String, String> {
    let bytes = download(id)?;
    let dir = unpack(store, id, &bytes)?;
    let result = store.install_dir(&dir, false);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// The `.tar.gz` of an extension.
pub fn download(id: &str) -> Result<Vec<u8>, String> {
    crate::store::check_id(id)?;
    let max_schema = crate::SCHEMA_VERSION.to_string();
    let resp = agent()
        .get(&format!("{}/extensions/{id}/download", api_url()))
        .query("min_schema_version", "0")
        .query("max_schema_version", &max_schema)
        .query("min_wasm_api_version", MIN_WASM_API)
        .query("max_wasm_api_version", MAX_WASM_API)
        .call()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(512 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Unpacks a downloaded archive next to the installed extensions; tar
/// refuses entries that would land outside the directory.
pub fn unpack(store: &Store, id: &str, archive: &[u8]) -> Result<PathBuf, String> {
    crate::store::check_id(id)?;
    let dir = store.root.join(format!("download-{id}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let gz = flate2::read::GzDecoder::new(archive);
    tar::Archive::new(gz)
        .unpack(&dir)
        .map_err(|e| format!("unpacking {id}: {e}"))?;
    Ok(dir)
}
