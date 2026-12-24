//! The features of a dev container (<https://containers.dev/features>):
//! install scripts published in container registries, fetched, put in the
//! order they need, and written as a Dockerfile that runs them on top of
//! the configuration's image.

use super::config::{pick, text, texts};
use nex_core::ssh::quote;
use serde_json::{Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The largest feature fetched.
const MAX_SIZE: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Feature {
    /// As devcontainer.json names it.
    pub reference: String,
    /// Its unpacked files.
    pub dir: PathBuf,
    /// Its devcontainer-feature.json.
    pub manifest: Value,
    /// The options given: an object, or a version.
    pub options: Value,
}

/// `ghcr.io/devcontainers/features/node:1` without its version.
pub fn unversioned(reference: &str) -> &str {
    let r = reference.split('@').next().unwrap_or(reference);
    match r.rfind(':') {
        Some(i) if !r[i..].contains('/') => &r[..i],
        _ => r,
    }
}

/// A feature in a registry.
#[derive(Debug, PartialEq)]
struct Oci {
    registry: String,
    path: String,
    /// A tag, or a digest.
    version: String,
}

fn parse_oci(reference: &str) -> Option<Oci> {
    let name = unversioned(reference);
    let version = reference[name.len()..].trim_start_matches([':', '@']);
    let (registry, path) = name.split_once('/')?;
    let ok = |c: char| c.is_ascii_alphanumeric() || "._-/".contains(c);
    if !(registry.contains('.') || registry.contains(':') || registry == "localhost")
        || !path.chars().all(ok)
        || !path.contains('/')
    {
        return None;
    }
    Some(Oci {
        registry: registry.to_string(),
        path: path.to_lowercase(),
        version: if version.is_empty() {
            "latest"
        } else {
            version
        }
        .to_string(),
    })
}

// ----- fetching --------------------------------------------------------------------

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout(Duration::from_secs(120))
        .try_proxy_from_env(true)
        .user_agent("NotepadEX")
        .build()
}

/// The parts of `Bearer realm="...",service="...",scope="..."`.
fn challenge(header: &str) -> Option<(String, String, String)> {
    let rest = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))?;
    let get = |key: &str| {
        let i = rest.find(&format!("{key}=\""))? + key.len() + 2;
        Some(rest[i..].split('"').next()?.to_string())
    };
    Some((
        get("realm")?,
        get("service").unwrap_or_default(),
        get("scope").unwrap_or_default(),
    ))
}

/// GET with the token a public registry gives to anyone.
fn get(
    agent: &ureq::Agent,
    url: &str,
    accept: &str,
    token: &mut Option<String>,
) -> Result<Vec<u8>, String> {
    for attempt in 0..2 {
        let mut req = agent.get(url).set("Accept", accept);
        if let Some(t) = token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        match req.call() {
            Ok(r) => {
                let mut out = Vec::new();
                r.into_reader()
                    .take(MAX_SIZE + 1)
                    .read_to_end(&mut out)
                    .map_err(|e| format!("{url}: {e}"))?;
                if out.len() as u64 > MAX_SIZE {
                    return Err(format!("{url}: too large"));
                }
                return Ok(out);
            }
            Err(ureq::Error::Status(401, r)) if attempt == 0 => {
                let (realm, service, scope) = r
                    .header("WWW-Authenticate")
                    .and_then(challenge)
                    .filter(|(realm, _, _)| realm.starts_with("https://"))
                    .ok_or_else(|| format!("{url}: the registry wants a login"))?;
                let answer: Value = agent
                    .get(&realm)
                    .query("service", &service)
                    .query("scope", &scope)
                    .call()
                    .map_err(|e| format!("{realm}: {e}"))?
                    .into_string()
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or_default();
                *token = text(&answer, "token")
                    .or_else(|| text(&answer, "access_token"))
                    .map(str::to_string);
            }
            Err(ureq::Error::Status(401 | 403, _)) => {
                return Err(format!(
                    "{url}: not allowed. Only public features can be fetched."
                ))
            }
            Err(ureq::Error::Status(404, _)) => return Err(format!("{url}: not found")),
            Err(e) => return Err(format!("{url}: {e}")),
        }
    }
    Err(format!("{url}: the registry refused its own token"))
}

/// A tar archive, compressed with gzip or not, unpacked in `dir`.
fn unpack(data: &[u8], dir: &Path) -> Result<(), String> {
    let gz;
    let data = if data.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(data)
            .take(MAX_SIZE * 8)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?;
        gz = out;
        &gz[..]
    } else {
        data
    };
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // `unpack` leaves out what would land outside `dir`
    tar::Archive::new(data)
        .unpack(dir)
        .map_err(|e| e.to_string())
}

/// The files of `data`, kept in the cache folder by their hash.
pub fn keep(data: &[u8], cache: &Path) -> Result<PathBuf, String> {
    let dir = cache.join(super::config::short_hash(&[data], 32));
    if !dir.join("devcontainer-feature.json").is_file() {
        let half = cache.join(format!(".{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&half);
        unpack(data, &half)?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&half, &dir).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

/// Finds the folder a feature like `./name` is in, on this computer.
type Folder<'a> = &'a dyn Fn(&str) -> Result<PathBuf, String>;

fn fetch(reference: &str, folder: Folder, cache: &Path) -> Result<PathBuf, String> {
    if reference.starts_with("./") || reference.starts_with("../") {
        return folder(reference);
    }
    if reference.starts_with("https://") {
        return keep(&get(&agent(), reference, "*/*", &mut None)?, cache);
    }
    let oci = parse_oci(reference).ok_or(
        "features are named like ghcr.io/owner/repository/feature:1, ./folder or https://...tgz",
    )?;
    let agent = agent();
    let mut token = None;
    let base = format!("https://{}/v2/{}", oci.registry, oci.path);
    let manifest = get(
        &agent,
        &format!("{base}/manifests/{}", oci.version),
        "application/vnd.oci.image.manifest.v1+json",
        &mut token,
    )?;
    let manifest: Value = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
    let digest = manifest["layers"][0]["digest"]
        .as_str()
        .ok_or("the registry gave no files for it")?;
    let data = get(&agent, &format!("{base}/blobs/{digest}"), "*/*", &mut token)?;
    let hex = super::config::sha256_hex(&data);
    if digest.strip_prefix("sha256:") != Some(hex.as_str()) {
        return Err("what the registry sent does not match its checksum".into());
    }
    keep(&data, cache)
}

/// Fetches `wanted` (`features` of devcontainer.json) and what they depend
/// on, in the order they are installed. `folder` finds the project's own.
pub fn resolve(
    wanted: &Map<String, Value>,
    order: &[String],
    folder: Folder,
    cache: &Path,
    log: &dyn Fn(String),
) -> Result<Vec<Feature>, String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let mut list: Vec<Feature> = Vec::new();
    let mut todo: Vec<(String, Value)> = wanted
        .iter()
        .filter(|(_, o)| **o != Value::Bool(false))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    while !todo.is_empty() {
        let (reference, options) = todo.remove(0);
        // a dependency that is there already, with options of its own, stays
        if list
            .iter()
            .any(|f| unversioned(&f.reference) == unversioned(&reference))
        {
            continue;
        }
        log(format!("Fetching feature {reference}"));
        let dir =
            fetch(&reference, folder, cache).map_err(|e| format!("Feature {reference}: {e}"))?;
        let manifest = super::config::read(&dir.join("devcontainer-feature.json"))
            .map_err(|e| format!("Feature {reference}: {e}"))?;
        if !dir.join("install.sh").is_file() {
            return Err(format!("Feature {reference}: it has no install.sh"));
        }
        if let Some(deps) = manifest.get("dependsOn").and_then(Value::as_object) {
            todo.extend(deps.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        list.push(Feature {
            reference,
            dir,
            manifest,
            options,
        });
    }
    sort(list, order)
}

/// Each feature after those it depends on (`dependsOn`) and those it asks
/// to follow when they are there (`installsAfter`); of the ones that could
/// be next, those of `overrideFeatureInstallOrder` first.
fn sort(mut list: Vec<Feature>, order: &[String]) -> Result<Vec<Feature>, String> {
    let mut out: Vec<Feature> = Vec::new();
    while !list.is_empty() {
        let waits_for = |f: &Feature| {
            let mut before: Vec<String> = f
                .manifest
                .get("dependsOn")
                .and_then(Value::as_object)
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            before.extend(texts(f.manifest.get("installsAfter")));
            list.iter().any(|o| {
                o.reference != f.reference
                    && before
                        .iter()
                        .any(|b| unversioned(b) == unversioned(&o.reference))
            })
        };
        let rank = |f: &Feature| {
            order
                .iter()
                .position(|o| unversioned(o) == unversioned(&f.reference))
                .unwrap_or(usize::MAX)
        };
        let next = list
            .iter()
            .enumerate()
            .filter(|(_, f)| !waits_for(f))
            .min_by_key(|(i, f)| (rank(f), *i))
            .map(|(i, _)| i)
            .ok_or(
                "The features wait for each other: their dependsOn or installsAfter go in a circle",
            )?;
        out.push(list.remove(next));
    }
    Ok(out)
}

// ----- installing -------------------------------------------------------------------

/// The name of an option as its install script sees it.
fn variable(option: &str) -> String {
    let s: String = option
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    let rest = s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
    if rest.len() == s.len() {
        s
    } else {
        format!("_{rest}")
    }
}

/// The options of a feature: the defaults, then what was given.
fn options(f: &Feature) -> Vec<(String, String)> {
    let word = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let mut out: Vec<(String, String)> = Vec::new();
    let mut set = |k: &str, v: Option<String>| {
        if let Some(v) = v {
            let k = variable(k);
            out.retain(|(o, _)| *o != k);
            out.push((k, v));
        }
    };
    if let Some(m) = f.manifest.get("options").and_then(Value::as_object) {
        for (k, o) in m {
            set(k, o.get("default").and_then(word));
        }
    }
    match &f.options {
        Value::Object(m) => m.iter().for_each(|(k, v)| set(k, word(v))),
        Value::String(s) => set("version", Some(s.clone())),
        _ => {}
    }
    out
}

/// `"text"` of a Dockerfile's ENV; `${PATH}` in it is still filled in.
fn env_text(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

const INSIDE: &str = "/tmp/nex-features";

/// Writes the Dockerfile that installs `list` on `base`, and the files it
/// needs, in folder `out`. `user`: the image's own user, who stays it.
pub fn write_build(
    list: &[Feature],
    base: &str,
    user: &str,
    remote_user: &str,
    container_user: &str,
    out: &Path,
) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(out);
    std::fs::create_dir_all(out)?;
    let home = |u: &str| {
        format!("$( (getent passwd {0} || grep -E \"^{0}:|^[^:]*:[^:]*:{0}:\" /etc/passwd || true) 2>/dev/null | head -n 1 | cut -d: -f6)", u)
    };
    let mut d = format!("FROM {base}\nUSER root\n");
    for (i, f) in list.iter().enumerate() {
        copy_dir(&f.dir, &out.join(i.to_string()))?;
        let mut env = format!(
            "_REMOTE_USER={r}\n_CONTAINER_USER={c}\n_REMOTE_USER_HOME={}\n_CONTAINER_USER_HOME={}\n",
            home(remote_user),
            home(container_user),
            r = quote(remote_user),
            c = quote(container_user),
        );
        for (k, v) in options(f) {
            env.push_str(&format!("{k}={}\n", quote(&v)));
        }
        std::fs::write(out.join(i.to_string()).join("nex-feature.env"), env)?;
        for (k, v) in f
            .manifest
            .get("containerEnv")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(v) = v.as_str() {
                d.push_str(&format!("ENV {k}={}\n", env_text(v)));
            }
        }
        d.push_str(&format!(
            "COPY {i}/ {INSIDE}/{i}/\nRUN cd {INSIDE}/{i} && chmod -R a+rx . && set -a && . ./nex-feature.env && set +a && ./install.sh\n"
        ));
    }
    d.push_str(&format!("RUN rm -rf {INSIDE}\n"));
    if !user.is_empty() {
        d.push_str(&format!("USER {user}\n"));
    }
    std::fs::write(out.join("Dockerfile"), d)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        // links are followed: the build context holds files only
        if e.path().is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// What the features add to the metadata of the container.
pub fn metadata(list: &[Feature]) -> Vec<Value> {
    list.iter().map(|f| pick(&f.manifest, true)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn feature(reference: &str, manifest: Value, options: Value) -> Feature {
        Feature {
            reference: reference.into(),
            dir: PathBuf::new(),
            manifest,
            options,
        }
    }

    #[test]
    fn references() {
        assert_eq!(unversioned("ghcr.io/a/b/node:1.2"), "ghcr.io/a/b/node");
        assert_eq!(unversioned("localhost:5000/a/b"), "localhost:5000/a/b");
        assert_eq!(
            unversioned("ghcr.io/a/b/node@sha256:ab"),
            "ghcr.io/a/b/node"
        );
        let o = parse_oci("ghcr.io/DevContainers/features/node:1").unwrap();
        assert_eq!(
            (o.registry.as_str(), o.path.as_str(), o.version.as_str()),
            ("ghcr.io", "devcontainers/features/node", "1")
        );
        assert_eq!(parse_oci("localhost:5000/a/b").unwrap().version, "latest");
        assert_eq!(
            parse_oci("ghcr.io/a/b@sha256:ab").unwrap().version,
            "sha256:ab"
        );
        assert!(parse_oci("node").is_none());
        assert!(parse_oci("owner/repo/feature").is_none());
        assert_eq!(
            challenge("Bearer realm=\"https://ghcr.io/token\",service=\"ghcr.io\",scope=\"repository:a:pull\""),
            Some(("https://ghcr.io/token".into(), "ghcr.io".into(), "repository:a:pull".into()))
        );
    }

    #[test]
    fn option_variables() {
        assert_eq!(variable("installZsh"), "INSTALLZSH");
        assert_eq!(variable("node-version"), "NODE_VERSION");
        assert_eq!(variable("2fast"), "_FAST");
        let manifest =
            json!({"options": {"version": {"default": "lts"}, "yarn": {"default": true}}});
        let sorted = |o: Value| {
            let mut v = options(&feature("x", manifest.clone(), o));
            v.sort();
            v
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            sorted(json!({"yarn": false})),
            [pair("VERSION", "lts"), pair("YARN", "false")]
        );
        assert_eq!(
            sorted(json!("20")),
            [pair("VERSION", "20"), pair("YARN", "true")]
        );
    }

    #[test]
    fn install_order() {
        let list = || {
            vec![
                feature(
                    "r.io/a/zsh:1",
                    json!({"installsAfter": ["r.io/a/common"]}),
                    json!({}),
                ),
                feature(
                    "r.io/a/app:1",
                    json!({"dependsOn": {"r.io/a/node:1": {}}}),
                    json!({}),
                ),
                feature(
                    "r.io/a/node:2",
                    json!({"installsAfter": ["r.io/a/absent"]}),
                    json!({}),
                ),
                feature("r.io/a/common:2", json!({}), json!({})),
            ]
        };
        let names = |order: &[String]| -> Vec<String> {
            sort(list(), order)
                .unwrap()
                .iter()
                .map(|f| {
                    unversioned(&f.reference)
                        .rsplit('/')
                        .next()
                        .unwrap()
                        .to_string()
                })
                .collect()
        };
        assert_eq!(names(&[]), ["node", "app", "common", "zsh"]);
        assert_eq!(
            names(&["r.io/a/common".into()]),
            ["common", "zsh", "node", "app"]
        );
        let circle = vec![
            feature(
                "r.io/a/x",
                json!({"dependsOn": {"r.io/a/y": {}}}),
                json!({}),
            ),
            feature(
                "r.io/a/y",
                json!({"dependsOn": {"r.io/a/x": {}}}),
                json!({}),
            ),
        ];
        assert!(sort(circle, &[]).is_err());
    }

    #[test]
    fn dockerfile() {
        let dir = std::env::temp_dir().join(format!("nex-devc-feat-{}", std::process::id()));
        let from = dir.join("src");
        std::fs::create_dir_all(from.join("lib")).unwrap();
        std::fs::write(from.join("install.sh"), "#!/bin/sh\n").unwrap();
        std::fs::write(from.join("lib/x"), "x").unwrap();
        let mut f = feature(
            "./x",
            json!({"options": {"msg": {"default": "it's $HOME"}}, "containerEnv": {"PATH": "/a \"b\":${PATH}"}}),
            json!({}),
        );
        f.dir = from;
        let out = dir.join("out");
        write_build(&[f], "base:1", "node", "vscode", "root", &out).unwrap();
        let d = std::fs::read_to_string(out.join("Dockerfile")).unwrap();
        assert!(
            d.starts_with("FROM base:1\nUSER root\nENV PATH=\"/a \\\"b\\\":${PATH}\"\nCOPY 0/ "),
            "{d}"
        );
        assert!(d.ends_with("USER node\n"), "{d}");
        let env = std::fs::read_to_string(out.join("0/nex-feature.env")).unwrap();
        assert!(env.contains("_REMOTE_USER=vscode\n"), "{env}");
        assert!(env.contains("MSG='it'\\''s $HOME'\n"), "{env}");
        assert!(out.join("0/lib/x").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
