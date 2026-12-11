//! GitHub releases, as zedex's `github_releases` crate reads them.

use crate::wit::latest::github::{GithubRelease, GithubReleaseAsset};
use anyhow::{anyhow, Context as _, Result};
use serde_json::Value;

fn headers() -> Vec<(String, String)> {
    let mut h = vec![(
        "Accept".to_string(),
        "application/vnd.github+json".to_string(),
    )];
    if let Ok(token) = std::env::var("GITHUB_TOKEN") {
        if !token.is_empty() {
            h.push(("Authorization".into(), format!("Bearer {token}")));
        }
    }
    h
}

fn release(v: &Value) -> GithubRelease {
    GithubRelease {
        version: v["tag_name"].as_str().unwrap_or_default().to_string(),
        assets: v["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| GithubReleaseAsset {
                name: a["name"].as_str().unwrap_or_default().to_string(),
                download_url: a["browser_download_url"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                digest: a["digest"].as_str().map(str::to_string),
            })
            .collect(),
    }
}

pub fn latest_release(
    repo: &str,
    require_assets: bool,
    pre_release: bool,
) -> Result<GithubRelease> {
    let url = format!("https://api.github.com/repos/{repo}/releases");
    let body = crate::http::get(&url, &headers())?;
    let list: Vec<Value> =
        serde_json::from_slice(&body).with_context(|| format!("reading the releases of {repo}"))?;
    list.iter()
        .filter(|r| r["prerelease"].as_bool() == Some(pre_release))
        .filter(|r| !require_assets || r["assets"].as_array().is_some_and(|a| !a.is_empty()))
        .map(release)
        .next()
        .ok_or_else(|| anyhow!("no release found in {repo}"))
}

pub fn release_by_tag(repo: &str, tag: &str) -> Result<GithubRelease> {
    let url = format!("https://api.github.com/repos/{repo}/releases/tags/{tag}");
    let body = crate::http::get(&url, &headers())?;
    let v: Value = serde_json::from_slice(&body)?;
    Ok(release(&v))
}
