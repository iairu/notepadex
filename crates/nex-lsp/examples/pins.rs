//! Writes `crates/nex-lsp/pins.json`: the version of every tool NotepadEX
//! installs, and the checksums it must have.
//!
//!     cargo run -p nex-lsp --example pins -- 2026-12-17 [ids...]
//!
//! The date is the newest a release may be, where its source says when it
//! was made: a week back, so that a release that turns out to be stolen or
//! broken is mostly gone before it is pinned. Without ids everything is
//! looked up; `github` stands for all downloads from GitHub, `other` for
//! the rest. It needs npm, uv and gem, and gh that is signed in helps, as
//! GitHub then answers more requests an hour. Check the servers after it (`--example check`).

use nex_lsp::install::{glob, NODE, NODE_FILES};
use nex_lsp::servers::{Download, Install, DEBUGGERS, PRETTIER, SERVERS};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

type Result<T> = std::result::Result<T, String>;

/// What the GitHub command line tool is signed in with, if it is there.
fn token() -> Option<&'static str> {
    static TOKEN: LazyLock<Option<String>> = LazyLock::new(|| {
        let mut gh = Command::new("gh");
        let out = gh.args(["auth", "token"]).output().ok()?;
        let token = String::from_utf8(out.stdout).ok()?.trim().to_string();
        (out.status.success() && !token.is_empty()).then_some(token)
    });
    TOKEN.as_deref()
}

fn get(url: &str) -> Result<Vec<u8>> {
    let mut request = ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .user_agent("NotepadEX-pins")
        .build()
        .get(url);
    if url.starts_with("https://api.github.com/") {
        if let Some(t) = token() {
            request = request.set("Authorization", &format!("Bearer {t}"));
        }
    }
    let mut body = Vec::new();
    request
        .call()
        .map_err(|e| format!("{url}: {e}"))?
        .into_reader()
        .read_to_end(&mut body)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok(body)
}

fn text(url: &str) -> Result<String> {
    String::from_utf8(get(url)?).map_err(|e| format!("{url}: {e}"))
}

fn json(url: &str) -> Result<Value> {
    serde_json::from_slice(&get(url)?).map_err(|e| format!("{url}: {e}"))
}

fn hash(url: &str) -> Result<String> {
    let bytes = get(url)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().map_err(|e| format!("{cmd:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{cmd:?}: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn text_of<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().ok_or_else(|| format!("no {key} in {v}"))
}

/// The newest release that has a file for every system.
fn github(d: &Download, before: &str) -> Result<Value> {
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=60",
        d.repo
    );
    let all = json(&url)?;
    let releases = all.as_array().ok_or("no releases")?;
    'release: for r in releases {
        if r["prerelease"] == true
            || r["draft"] == true
            || text_of(r, "published_at")?.get(..10) > Some(before)
        {
            continue;
        }
        let mut files = Map::new();
        for (system, pattern) in d.assets {
            let assets = r["assets"].as_array().ok_or("no assets")?;
            let Some(a) = assets
                .iter()
                .find(|a| a["name"].as_str().is_some_and(|n| glob(pattern, n)))
            else {
                continue 'release;
            };
            let url = text_of(a, "browser_download_url")?;
            // GitHub knows the checksum of what was uploaded since 2025
            let sha256 = match a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")) {
                Some(sum) => sum.to_string(),
                None => hash(url)?,
            };
            files.insert(system.to_string(), json!({"url": url, "sha256": sha256}));
        }
        return Ok(json!({"version": text_of(r, "tag_name")?, "files": files}));
    }
    Err(format!("no release of {} has all the files", d.repo))
}

fn jdtls() -> Result<Value> {
    let base = "https://download.eclipse.org/jdtls/milestones";
    let page = text(&format!("{base}/"))?;
    let version = page
        .split("milestones/")
        .filter_map(|s| s.split(['\'', '"', '/', '<']).next())
        .filter_map(|s| {
            let parts: Option<Vec<u32>> = s.split('.').map(|p| p.parse().ok()).collect();
            Some((parts?, s))
        })
        .max()
        .ok_or("no milestone of jdtls")?
        .1;
    let name = text(&format!("{base}/{version}/latest.txt"))?;
    let url = format!("{base}/{version}/{}", name.trim());
    let sum = text(&format!("{url}.sha256"))?;
    let sum = sum.split_whitespace().next().unwrap_or_default();
    Ok(json!({"version": version, "files": {"any": {"url": url, "sha256": sum}}}))
}

fn terraform(d: &Download, before: &str) -> Result<Value> {
    let all = json("https://api.releases.hashicorp.com/v1/releases/terraform-ls?limit=20")?;
    let version = all
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| {
            r["is_prerelease"] != true
                && r["timestamp_created"].as_str().and_then(|t| t.get(..10)) <= Some(before)
        })
        .and_then(|r| r["version"].as_str())
        .ok_or("no terraform-ls")?;
    let sums = text(&format!(
        "https://releases.hashicorp.com/terraform-ls/{version}/terraform-ls_{version}_SHA256SUMS"
    ))?;
    let mut files = Map::new();
    for (system, url) in d.assets {
        let url = url.replace("${version}", version);
        files.insert(system.to_string(), listed(&sums, &url)?);
    }
    Ok(json!({"version": version, "files": files}))
}

/// The file at `url` with its line of a SHA256SUMS file.
fn listed(sums: &str, url: &str) -> Result<Value> {
    let name = url.rsplit('/').next().unwrap_or(url);
    let sum = sums
        .lines()
        .filter_map(|l| l.split_once("  "))
        .find(|(_, n)| *n == name)
        .ok_or_else(|| format!("no checksum of {name}"))?
        .0;
    Ok(json!({"url": url, "sha256": sum}))
}

fn node(before: &str) -> Result<Value> {
    let all = json("https://nodejs.org/dist/index.json")?;
    let version = all
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["lts"].is_string() && r["date"].as_str() <= Some(before))
        .and_then(|r| r["version"].as_str())
        .ok_or("no Node.js LTS")?;
    let base = format!("https://nodejs.org/dist/{version}");
    let sums = text(&format!("{base}/SHASUMS256.txt"))?;
    let mut files = Map::new();
    for (system, end) in NODE_FILES {
        let url = format!("{base}/node-{version}-{end}");
        files.insert(system.to_string(), listed(&sums, &url)?);
    }
    Ok(json!({"version": version, "files": files}))
}

fn java(major: &str) -> Result<Value> {
    let mut files = Map::new();
    let mut version = String::new();
    for (system, os, arch) in [
        ("linux-x64", "linux", "x64"),
        ("linux-arm64", "linux", "aarch64"),
        ("macos-x64", "mac", "x64"),
        ("macos-arm64", "mac", "aarch64"),
        ("windows-x64", "windows", "x64"),
        ("windows-arm64", "windows", "aarch64"),
    ] {
        let found = json(&format!(
            "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?image_type=jre&vendor=eclipse&os={os}&architecture={arch}"
        ))?;
        let Some(r) = found.get(0) else {
            println!("  Java {major} has none for {system}");
            continue;
        };
        version = text_of(r, "release_name")?.to_string();
        let p = &r["binary"]["package"];
        files.insert(
            system.to_string(),
            json!({"url": text_of(p, "link")?, "sha256": text_of(p, "checksum")?}),
        );
    }
    Ok(json!({"version": version, "files": files}))
}

fn npm(packages: &[&str], before: &str, dir: &Path) -> Result<Value> {
    run(Command::new("npm")
        .args(["install", "--package-lock-only", "--ignore-scripts"])
        .args(["--no-fund", "--no-audit", "--save-exact"])
        .arg(format!("--before={before}"))
        .args(packages)
        .current_dir(dir))?;
    let lock = std::fs::read(dir.join("package-lock.json")).map_err(|e| e.to_string())?;
    let mut lock: Value = serde_json::from_slice(&lock).map_err(|e| e.to_string())?;
    let name = packages[0]
        .rfind('@')
        .filter(|at| *at > 0)
        .map_or(packages[0], |at| &packages[0][..at]);
    let version = lock["packages"][format!("node_modules/{name}")]["version"].clone();
    let files = lock["packages"].as_object_mut().ok_or("no packages")?;
    for (at, p) in files.iter_mut().filter(|(at, _)| !at.is_empty()) {
        // (a package from a git repository is named by its commit)
        let commit = p["resolved"]
            .as_str()
            .and_then(|r| r.strip_prefix("git+")?.split('#').nth(1))
            .is_some_and(|c| c.len() == 40);
        if p["integrity"].as_str().is_none() && p["inBundle"] != true && !commit {
            return Err(format!("{at} has no checksum"));
        }
        for key in ["license", "funding", "deprecated"] {
            p.as_object_mut().expect("a package").remove(key);
        }
    }
    let files = lock["packages"].take();
    Ok(json!({"version": version, "packages": files}))
}

fn pip(packages: &[&str], before: &str, dir: &Path) -> Result<Value> {
    std::fs::write(dir.join("in.txt"), packages.join("\n")).map_err(|e| e.to_string())?;
    let lines = run(Command::new("uv")
        .args(["pip", "compile", "in.txt", "--universal", "--quiet"])
        .args(["--generate-hashes", "--no-header", "--no-annotate"])
        .args(["--python-version", "3.10", "--exclude-newer", before])
        .current_dir(dir))?;
    let name = packages[0].split(['[', '<']).next().unwrap_or_default();
    let version = lines
        .lines()
        .find_map(|l| l.strip_prefix(name)?.split("==").nth(1)?.split(' ').next())
        .ok_or_else(|| format!("no version of {name}"))?;
    let lines: Vec<&str> = lines.lines().collect();
    Ok(json!({"version": version, "requirements": lines}))
}

/// The gem with everything it needs, "name:version" each.
fn gem(name: &str, dir: &Path) -> Result<Value> {
    run(Command::new("gem")
        .args(["install", "--no-document", "--install-dir"])
        .arg(dir)
        .arg("--bindir")
        .arg(dir.join("bin"))
        .arg(name))?;
    let mut all = Vec::new();
    let mut version = String::new();
    for f in std::fs::read_dir(dir.join("specifications")).map_err(|e| e.to_string())? {
        let file = f.map_err(|e| e.to_string())?.path();
        if file.extension().is_none_or(|e| e != "gemspec") {
            continue;
        }
        let spec = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        let field = |key: &str| {
            let rest = spec.split(&format!("s.{key} = \"")).nth(1)?;
            rest.split('"').next().map(str::to_string)
        };
        let (n, v) = field("name").zip(field("version")).ok_or("a gemspec")?;
        if n == name {
            version = v.clone();
        }
        all.push(format!("{n}:{v}"));
    }
    all.sort();
    Ok(json!({"version": version, "gems": all}))
}

fn go(module: &str) -> Result<Value> {
    let v = json(&format!("https://proxy.golang.org/{module}/@latest"))?;
    Ok(json!({"version": text_of(&v, "Version")?}))
}

fn cargo(name: &str) -> Result<Value> {
    let at = format!("{}/{}/{name}", &name[..2], &name[2..4]);
    let lines = text(&format!("https://index.crates.io/{at}"))?;
    let version = lines
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["yanked"] != true)
        .find_map(|v| v["vers"].as_str().map(str::to_string))
        .filter(|v| !v.contains('-'))
        .ok_or("no version")?;
    Ok(json!({"version": version}))
}

fn dotnet(name: &str) -> Result<Value> {
    let v = json(&format!(
        "https://api.nuget.org/v3-flatcontainer/{name}/index.json"
    ))?;
    let version = v["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .rfind(|v| !v.contains('-'))
        .ok_or("no version")?;
    Ok(json!({"version": version}))
}

fn nix() -> Result<Value> {
    let rev = text("https://channels.nixos.org/nixos-unstable/git-revision")?;
    Ok(json!({"version": rev.trim()}))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let before = args.next().filter(|a| a.len() == 10);
    let before = before.expect("the newest day a release may be from, as 2026-12-17");
    let only: Vec<String> = args.collect();
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("pins.json");
    let mut pins: Map<String, Value> = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let tmp = std::env::temp_dir().join(format!("nex-pins-{}", std::process::id()));

    let mut wanted: Vec<(&str, Install)> = SERVERS
        .iter()
        .chain([&PRETTIER])
        .map(|s| (s.id, s.install))
        .chain(DEBUGGERS.iter().map(|(id, d)| (*id, Install::GitHub(d))))
        .filter(|(_, i)| !matches!(i, Install::Manual | Install::BuiltIn))
        .collect();
    // (Install::Manual: looked up by their names below)
    wanted.extend([NODE, "java-21", "java-25"].map(|id| (id, Install::Manual)));

    let mut failed = false;
    for (id, install) in wanted {
        let group = match install {
            Install::GitHub(_) => "github",
            _ => "other",
        };
        if !only.is_empty() && !only.iter().any(|o| o == id || o == group) {
            continue;
        }
        let dir = tmp.join(id);
        std::fs::create_dir_all(&dir).expect("a temporary folder");
        let found = match install {
            Install::GitHub(d) => github(d, &before),
            Install::Url(_) if id == "jdtls" => jdtls(),
            Install::Url(d) => terraform(d, &before),
            Install::Npm(p) => npm(p, &before, &dir),
            Install::Pip(p) => pip(p, &before, &dir),
            Install::Gem(g) => gem(g, &dir),
            Install::Go(m) => go(m),
            Install::Cargo(c) => cargo(c),
            Install::Dotnet(t) => dotnet(t),
            Install::Nix(_) => nix(),
            Install::Manual | Install::BuiltIn => match id.strip_prefix("java-") {
                Some(major) => java(major),
                None => node(&before),
            },
        };
        match found {
            Ok(pin) => {
                println!("{id}: {}", pin["version"].as_str().unwrap_or("?"));
                pins.insert(id.to_string(), pin);
            }
            Err(e) => {
                failed = true;
                println!("FAILED {id}: {e}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let text = serde_json::to_string_pretty(&pins).expect("JSON");
    std::fs::write(&file, text + "\n").expect("pins.json");
    std::process::exit(failed.into());
}
