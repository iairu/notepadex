//! GitHub releases, as zedex's `github_releases` crate reads them.

use crate::wit::latest::github::{GithubRelease, GithubReleaseAsset};
use anyhow::{anyhow, Context as _, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;

static TOKEN: Mutex<String> = Mutex::new(String::new());

/// The token to ask GitHub's API with, for its higher limit of requests;
/// empty: none. It comes from the application's settings, never from the
/// environment.
pub fn set_token(token: &str) {
    *TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = token.trim().to_string();
}

fn headers(token: &str) -> Vec<(String, String)> {
    let mut h = vec![("Accept".into(), "application/vnd.github+json".into())];
    if !token.is_empty() {
        h.push(("Authorization".into(), format!("Bearer {token}")));
    }
    h
}

/// What GitHub's API answers.
fn ask(url: &str) -> Result<Vec<u8>> {
    let token = TOKEN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut r = crate::http::send("GET", url, &headers(&token), None, 16)?;
    // a token that is no longer valid is no reason to install nothing
    if r.status == 401 && !token.is_empty() {
        r = crate::http::send("GET", url, &headers(""), None, 16)?;
    }
    answered(url, r)
}

fn answered(url: &str, r: crate::http::Response) -> Result<Vec<u8>> {
    let none_left = r
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("x-ratelimit-remaining") && v == "0");
    anyhow::ensure!(
        !(r.status == 429 || r.status == 403 && none_left),
        "GitHub answers no more requests for now. Try again later, or add a token in \
         Preferences > Integrations."
    );
    crate::http::body(url, r)
}

/// The SHA-256 GitHub gave for each asset it listed, by its address: an
/// extension that downloads one gets that file or none.
static DIGESTS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// The SHA-256 the file at `url` must have, if GitHub said so.
pub fn digest(url: &str) -> Option<String> {
    let known = DIGESTS.lock().unwrap_or_else(|e| e.into_inner());
    known.get(url).cloned()
}

fn remember_digests(v: &Value) {
    let mut known = DIGESTS.lock().unwrap_or_else(|e| e.into_inner());
    for a in v["assets"].as_array().into_iter().flatten() {
        let sum = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:"));
        if let (Some(url), Some(sum)) = (a["browser_download_url"].as_str(), sum) {
            known.insert(url.to_string(), sum.to_string());
        }
    }
}

fn release(v: &Value) -> GithubRelease {
    remember_digests(v);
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

/// `repo` as an extension gives it, checked to be `owner/name` and
/// nothing more: the request may carry the user's token, so an extension
/// must not steer it to another API path (`../`, `?`, `#`).
fn checked_repo(repo: &str) -> Result<&str> {
    let part_ok = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    match repo.split_once('/') {
        Some((owner, name)) if part_ok(owner) && part_ok(name) => Ok(repo),
        _ => Err(anyhow!("not a GitHub repository (owner/name): {repo:?}")),
    }
}

/// A tag as one URL path segment.
fn encoded_tag(tag: &str) -> Result<String> {
    anyhow::ensure!(
        !tag.is_empty() && tag != "." && tag != "..",
        "bad tag {tag:?}"
    );
    let mut out = String::new();
    for b in tag.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'+') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(out)
}

pub fn latest_release(
    repo: &str,
    require_assets: bool,
    pre_release: bool,
) -> Result<GithubRelease> {
    let repo = checked_repo(repo)?;
    let url = format!("https://api.github.com/repos/{repo}/releases");
    let body = ask(&url)?;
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
    let repo = checked_repo(repo)?;
    let tag = encoded_tag(tag)?;
    let url = format!("https://api.github.com/repos/{repo}/releases/tags/{tag}");
    let body = ask(&url)?;
    let v: Value = serde_json::from_slice(&body)?;
    Ok(release(&v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repos_are_owner_and_name_only() {
        assert_eq!(
            checked_repo("zed-industries/zed").unwrap(),
            "zed-industries/zed"
        );
        assert!(checked_repo("rust-lang/rust-analyzer").is_ok());
        assert!(checked_repo("a.b/c_d").is_ok());
        for bad in [
            "", "zed", "/zed", "zed/", "a/b/c", "../user", "a/..", "a/b?x=1", "a/b#x", "a/b%2F..",
            "a b/c", "a/b\\c",
        ] {
            assert!(checked_repo(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_token_is_sent_only_when_there_is_one() {
        assert_eq!(headers("").len(), 1);
        let sent = headers("FAKE SECRET");
        assert_eq!(
            sent[1],
            ("Authorization".into(), "Bearer FAKE SECRET".into())
        );
    }

    #[test]
    fn the_limit_of_requests_is_explained() {
        let ask = |status, left: &str| {
            let r = crate::http::Response {
                status,
                headers: vec![("X-RateLimit-Remaining".into(), left.into())],
                body: Box::new(&b"[]"[..]),
            };
            answered("https://api.github.com/x", r).map_err(|e| e.to_string())
        };
        assert_eq!(ask(200, "0").unwrap(), b"[]");
        assert!(ask(403, "0").unwrap_err().contains("Try again later"));
        assert!(ask(429, "5").unwrap_err().contains("Try again later"));
        assert!(ask(403, "5").unwrap_err().contains("status code 403"));
    }

    #[test]
    fn tags_stay_one_path_segment() {
        assert_eq!(encoded_tag("v1.2.3").unwrap(), "v1.2.3");
        assert_eq!(encoded_tag("2024-01-01+build").unwrap(), "2024-01-01+build");
        assert_eq!(encoded_tag("a/../b").unwrap(), "a%2F..%2Fb");
        assert_eq!(encoded_tag("x?y#z").unwrap(), "x%3Fy%23z");
        assert!(encoded_tag("").is_err());
        assert!(encoded_tag("..").is_err());
    }
}
