//! devcontainer.json as the Dev Containers specification has it
//! (<https://containers.dev/implementors/json_reference/>): where it is
//! found, its variables, and what `docker run` and Docker Compose are given
//! for it. Nothing here runs anything.

use nex_core::container;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The configurations of `folder`: `.devcontainer/devcontainer.json`,
/// `.devcontainer.json` and `.devcontainer/<name>/devcontainer.json`.
pub fn find(folder: &Path) -> Vec<PathBuf> {
    let dir = folder.join(".devcontainer");
    let mut out = vec![
        dir.join("devcontainer.json"),
        folder.join(".devcontainer.json"),
    ];
    let mut named: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("devcontainer.json"))
        .collect();
    named.sort();
    out.extend(named);
    out.retain(|p| p.is_file());
    out
}

/// JSON with comments and trailing commas.
pub fn parse(text: &str) -> Result<Value, String> {
    // twice: a comment may stand between a comma and the bracket after it
    let plain = crate::tasks::strip_jsonc(&crate::tasks::strip_jsonc(
        text.trim_start_matches('\u{feff}'),
    ));
    match serde_json::from_str(&plain) {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err("it is not a JSON object".into()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn read(path: &Path) -> Result<Value, String> {
    std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| parse(&t))
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str().filter(|s| !s.is_empty())
}

/// A text or a list of texts.
pub fn texts(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// `path` as Docker takes it: without the `\\?\` that Windows' canonical
/// paths start with.
pub fn plain_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(unc) => format!(r"\\{unc}"),
            None => rest.to_string(),
        },
        None => s.into_owned(),
    }
}

/// The last name of a path of this computer, of Windows or not.
pub fn base_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}

// ----- variables -------------------------------------------------------------------

/// What the variables of devcontainer.json stand for.
pub struct Vars<'a> {
    pub local_folder: &'a str,
    pub container_folder: &'a str,
    pub id: &'a str,
    pub env: &'a dyn Fn(&str) -> Option<String>,
}

impl Vars<'_> {
    fn value(&self, name: &str) -> Option<String> {
        let mut it = name.splitn(3, ':');
        let kind = it.next()?;
        let arg = it.next();
        Some(match (kind, arg) {
            ("localEnv" | "env", Some(var)) => {
                (self.env)(var).unwrap_or_else(|| it.next().unwrap_or("").to_string())
            }
            ("localWorkspaceFolder", None) => self.local_folder.to_string(),
            ("localWorkspaceFolderBasename", None) => base_name(self.local_folder).to_string(),
            ("containerWorkspaceFolder", None) => self.container_folder.to_string(),
            ("containerWorkspaceFolderBasename", None) => {
                base_name(self.container_folder).to_string()
            }
            ("devcontainerId", None) => self.id.to_string(),
            // ${containerEnv:...} is filled in once the container runs
            _ => return None,
        })
    }

    pub fn fill_str(&self, s: &str) -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find("${") {
            out.push_str(&rest[..i]);
            let Some(end) = rest[i..].find('}').map(|e| e + i) else {
                out.push_str(&rest[i..]);
                return out;
            };
            match self.value(&rest[i + 2..end]) {
                Some(v) => out.push_str(&v),
                None => out.push_str(&rest[i..=end]),
            }
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        out
    }

    pub fn fill(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.fill_str(s)),
            Value::Array(a) => a.iter().map(|v| self.fill(v)).collect(),
            Value::Object(m) => {
                Value::Object(m.iter().map(|(k, v)| (k.clone(), self.fill(v))).collect())
            }
            v => v.clone(),
        }
    }
}

/// `${devcontainerId}` as the specification computes it: the SHA-256 of the
/// labels that identify the container, in base 32 (`0`-`9`, `a`-`v`).
pub fn id(local_folder: &str, config_file: &str) -> String {
    use sha2::Digest;
    let labels = format!(
        "{{{}:{},{}:{}}}",
        json!(container::LABEL_CONFIG),
        json!(config_file),
        json!(container::LABEL_FOLDER),
        json!(local_folder)
    );
    let hash = sha2::Sha256::digest(labels.as_bytes());
    // 256 bits, right aligned in 52 digits of 5
    let bit = |i: usize| (hash[i / 8] >> (7 - i % 8)) & 1;
    (0..52)
        .map(|d| {
            let v = (0..5).fold(0, |v, b| {
                let at = d * 5 + b;
                v * 2 + if at < 4 { 0 } else { bit(at - 4) }
            });
            b"0123456789abcdefghijklmnopqrstuv"[v as usize] as char
        })
        .collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The first `n` hexadecimal digits of the SHA-256 of `parts`.
pub fn short_hash(parts: &[&[u8]], n: usize) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    hex[..n].to_string()
}

/// The name of the container of `folder`: the same after a rebuild, so the
/// open files and the workspace of NotepadEX still lead to it.
pub fn container_name(folder: &str, config: &str) -> String {
    let mut base: String = base_name(folder)
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(30)
        .collect();
    base = base.trim_matches('-').to_string();
    if base.is_empty() {
        base = "folder".into();
    }
    format!(
        "nex-{base}-{}",
        short_hash(&[folder.as_bytes(), config.as_bytes()], 8)
    )
}

// ----- the workspace ---------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Workspace {
    /// The `--mount` that brings the files in (none with Compose).
    pub mount: Option<String>,
    /// The folder opened in the container.
    pub folder: String,
    /// The folder of the container that holds the repository.
    pub root: String,
}

/// A field of `--mount`, which are comma-separated values.
fn field(key: &str, value: &str) -> String {
    let f = format!("{key}={value}");
    if f.contains([',', '"']) {
        format!("\"{}\"", f.replace('"', "\"\""))
    } else {
        f
    }
}

/// Where the files of `folder` are in the container. The whole repository
/// (`git_root`, at or above `folder`) comes in, so that git works.
pub fn workspace(cfg: &Value, folder: &Path, git_root: &Path) -> Workspace {
    let given = text(cfg, "workspaceFolder").map(|f| {
        let f = f.trim_end_matches('/');
        if f.is_empty() { "/" } else { f }.to_string()
    });
    if cfg.get("dockerComposeFile").is_some() {
        let folder = given.unwrap_or_else(|| "/".into());
        return Workspace {
            mount: None,
            root: folder.clone(),
            folder,
        };
    }
    if let Some(mount) = cfg.get("workspaceMount").and_then(Value::as_str) {
        let folder =
            given.unwrap_or_else(|| format!("/workspaces/{}", base_name(&plain_path(folder))));
        return Workspace {
            mount: Some(mount.to_string()).filter(|m| !m.is_empty()),
            root: folder.clone(),
            folder,
        };
    }
    let source = plain_path(git_root);
    let root = format!("/workspaces/{}", base_name(&source));
    let mut inside = root.clone();
    if let Ok(rel) = folder.strip_prefix(git_root) {
        for c in rel.components() {
            inside.push('/');
            inside.push_str(&c.as_os_str().to_string_lossy());
        }
    }
    Workspace {
        mount: Some(format!(
            "type=bind,{},{}",
            field("source", &source),
            field("target", &root)
        )),
        folder: given.unwrap_or(inside),
        root,
    }
}

// ----- image, features and devcontainer.json together ---------------------------------

/// The properties that a configuration, and a feature, leave in the
/// `devcontainer.metadata` label.
const KEPT: &[&str] = &[
    "onCreateCommand",
    "updateContentCommand",
    "postCreateCommand",
    "postStartCommand",
    "postAttachCommand",
    "waitFor",
    "mounts",
    "containerEnv",
    "containerUser",
    "init",
    "privileged",
    "capAdd",
    "securityOpt",
    "entrypoint",
    "remoteUser",
    "userEnvProbe",
    "remoteEnv",
    "overrideCommand",
    "portsAttributes",
    "forwardPorts",
    "shutdownAction",
    "updateRemoteUserUID",
];

/// The part of a configuration that goes in the metadata. A feature's
/// `containerEnv` is in its image already, and its `id` says whose it is.
pub fn pick(cfg: &Value, feature: bool) -> Value {
    let mut m = Map::new();
    if feature {
        if let Some(id) = cfg.get("id") {
            m.insert("id".into(), id.clone());
        }
    }
    for k in KEPT {
        if feature && *k == "containerEnv" {
            continue;
        }
        if let Some(v) = cfg.get(k) {
            m.insert(k.to_string(), v.clone());
        }
    }
    Value::Object(m)
}

pub fn any(meta: &[Value], key: &str) -> bool {
    meta.iter()
        .any(|m| m.get(key).and_then(Value::as_bool) == Some(true))
}

pub fn last_bool(meta: &[Value], key: &str) -> Option<bool> {
    meta.iter().rev().find_map(|m| m.get(key)?.as_bool())
}

/// The texts of `key` in every entry, each once.
pub fn union(meta: &[Value], key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in meta.iter().flat_map(|m| texts(m.get(key))) {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// `containerEnv` of every entry, the last value of a name.
pub fn container_env(meta: &[Value]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in meta
        .iter()
        .filter_map(|m| m.get("containerEnv")?.as_object())
        .flatten()
    {
        let Some(v) = v.as_str() else { continue };
        out.retain(|(o, _)| o != k);
        // what an image says of its own PATH is in the image
        if !v.contains("${") {
            out.push((k.clone(), v.to_string()));
        }
    }
    out
}

/// One mount as its fields, from `type=bind,source=...` or an object.
fn mount_fields(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::String(s) => {
            // comma-separated values, a field in quotes may hold commas
            let mut fields = vec![String::new()];
            let mut quoted = false;
            for c in s.chars() {
                match c {
                    '"' => quoted = !quoted,
                    ',' if !quoted => fields.push(String::new()),
                    c => fields.last_mut().expect("field").push(c),
                }
            }
            fields
                .iter()
                .filter(|f| !f.is_empty())
                .map(|f| {
                    let (k, v) = f.split_once('=').unwrap_or((f, ""));
                    let k = match k {
                        "src" => "source",
                        "dst" | "destination" => "target",
                        k => k,
                    };
                    (k.to_string(), v.to_string())
                })
                .collect()
        }
        Value::Object(m) => m
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect(),
        _ => Vec::new(),
    }
}

/// `mounts` of every entry; the last one of a target counts.
pub fn mounts(meta: &[Value]) -> Vec<Vec<(String, String)>> {
    let target = |m: &[(String, String)]| {
        m.iter()
            .find(|(k, _)| k == "target")
            .map(|(_, v)| v.clone())
    };
    let mut out: Vec<Vec<(String, String)>> = Vec::new();
    for v in meta
        .iter()
        .filter_map(|m| m.get("mounts")?.as_array())
        .flatten()
    {
        let m = mount_fields(v);
        let Some(t) = target(&m) else { continue };
        out.retain(|o| target(o).as_ref() != Some(&t));
        out.push(m);
    }
    out
}

fn mount_text(fields: &[(String, String)]) -> String {
    fields
        .iter()
        .map(|(k, v)| if v.is_empty() { k.clone() } else { field(k, v) })
        .collect::<Vec<_>>()
        .join(",")
}

/// The script a container runs to stay up (`overrideCommand`): the entry
/// points of features first, then the command it is given, if any.
pub fn keep_alive(meta: &[Value]) -> String {
    let mut s = String::from("echo Container started\ntrap \"exit 0\" 15\n");
    for e in meta.iter().filter_map(|m| text(m, "entrypoint")) {
        s.push_str(e);
        s.push('\n');
    }
    s.push_str("exec \"$@\"\nwhile sleep 1 & wait $!; do :; done");
    s
}

/// What an image (`docker image inspect`) runs by itself.
pub fn image_command(image: &Value) -> Vec<String> {
    let mut c = texts(image["Config"].get("Entrypoint"));
    c.extend(texts(image["Config"].get("Cmd")));
    c
}

/// The labels of the container.
pub struct Labels<'a> {
    pub folder: &'a str,
    pub config: &'a str,
    pub name: &'a str,
    pub hash: &'a str,
}

fn labels(l: &Labels, place: &Workspace, meta: &[Value]) -> Vec<(String, String)> {
    [
        (container::LABEL_FOLDER, l.folder.to_string()),
        (container::LABEL_CONFIG, l.config.to_string()),
        (container::LABEL_METADATA, json!(meta).to_string()),
        (container::LABEL_WORKSPACE, place.folder.clone()),
        (container::LABEL_NAME, l.name.to_string()),
        (container::LABEL_HASH, l.hash.to_string()),
    ]
    .map(|(k, v)| (k.to_string(), v))
    .to_vec()
}

/// The arguments of `docker run` for a configuration with an image or a
/// Dockerfile. `more`: options of the engine (Podman).
#[allow(clippy::too_many_arguments)]
pub fn run_args(
    name: &str,
    cfg: &Value,
    meta: &[Value],
    place: &Workspace,
    l: &Labels,
    image: &str,
    details: &Value,
    more: &[String],
) -> Vec<String> {
    let mut a: Vec<String> = vec!["run".into(), "-d".into()];
    let own = texts(cfg.get("runArgs"));
    let named = own
        .iter()
        .any(|o| o == "--name" || o.starts_with("--name="));
    if !named {
        a.extend(["--name".into(), name.to_string()]);
    }
    for (k, v) in labels(l, place, meta) {
        a.extend(["-l".into(), format!("{k}={v}")]);
    }
    if let Some(m) = &place.mount {
        a.extend(["--mount".into(), m.clone()]);
    }
    for m in mounts(meta) {
        a.extend(["--mount".into(), mount_text(&m)]);
    }
    for (k, v) in container_env(meta) {
        a.extend(["-e".into(), format!("{k}={v}")]);
    }
    if let Some(u) = container::last_text(meta, "containerUser") {
        a.extend(["-u".into(), u]);
    }
    if any(meta, "init") {
        a.push("--init".into());
    }
    if any(meta, "privileged") {
        a.push("--privileged".into());
    }
    for c in union(meta, "capAdd") {
        a.extend(["--cap-add".into(), c]);
    }
    for s in union(meta, "securityOpt") {
        a.extend(["--security-opt".into(), s]);
    }
    let ports = match cfg.get("appPort") {
        Some(Value::Array(p)) => p.clone(),
        Some(p) => vec![p.clone()],
        None => Vec::new(),
    };
    for p in ports {
        match p {
            Value::Number(n) => a.extend(["-p".into(), format!("127.0.0.1:{n}:{n}")]),
            Value::String(s) => a.extend(["-p".into(), s]),
            _ => {}
        }
    }
    a.extend(more.iter().cloned());
    a.extend(own);
    a.extend(["--entrypoint".into(), "/bin/sh".into(), image.to_string()]);
    a.extend(["-c".into(), keep_alive(meta), "-".into()]);
    if last_bool(meta, "overrideCommand") == Some(false) {
        a.extend(image_command(details));
    }
    a
}

/// `$` doubled: Compose fills in variables of its own.
fn escape_compose(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace('$', "$$")),
        Value::Array(a) => a.iter().map(escape_compose).collect(),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), escape_compose(v)))
                .collect(),
        ),
        v => v.clone(),
    }
}

/// The Compose file laid over the project's own: what devcontainer.json,
/// the image and the features add to `service`. `image`: the image with
/// the features in it; `config`: the service as Compose reads it. JSON,
/// which is YAML too.
pub fn compose_override(
    service: &str,
    config: &Value,
    meta: &[Value],
    place: &Workspace,
    l: &Labels,
    image: Option<&str>,
    details: &Value,
) -> Value {
    let mut s = Map::new();
    let mut volumes = Map::new();
    let pairs = |list: Vec<(String, String)>| {
        Value::Object(
            list.into_iter()
                .map(|(k, v)| (k, Value::String(v)))
                .collect(),
        )
    };
    s.insert("labels".into(), pairs(labels(l, place, meta)));
    let env = container_env(meta);
    if !env.is_empty() {
        s.insert("environment".into(), pairs(env));
    }
    if let Some(u) = container::last_text(meta, "containerUser") {
        s.insert("user".into(), json!(u));
    }
    for k in ["init", "privileged"] {
        if any(meta, k) {
            s.insert(k.into(), json!(true));
        }
    }
    for (k, of) in [("cap_add", "capAdd"), ("security_opt", "securityOpt")] {
        let list = union(meta, of);
        if !list.is_empty() {
            s.insert(k.into(), json!(list));
        }
    }
    let mut mounted = Vec::new();
    for m in mounts(meta) {
        let get = |key: &str| m.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let kind = get("type").unwrap_or("volume");
        let mut o = json!({"type": kind, "target": get("target")});
        if let Some(source) = get("source") {
            o["source"] = json!(source);
            if kind == "volume" {
                volumes.insert(source.to_string(), json!({ "name": source }));
            }
        }
        if m.iter()
            .any(|(k, v)| (k == "readonly" || k == "ro") && v != "false")
        {
            o["read_only"] = json!(true);
        }
        mounted.push(o);
    }
    if !mounted.is_empty() {
        s.insert("volumes".into(), Value::Array(mounted));
    }
    if let Some(i) = image {
        s.insert("image".into(), json!(i));
    }
    // a service keeps its own command, unless it is overridden or features
    // have entry points to run before it
    let over = last_bool(meta, "overrideCommand") == Some(true);
    if over || meta.iter().any(|m| text(m, "entrypoint").is_some()) {
        s.insert(
            "entrypoint".into(),
            json!(["/bin/sh", "-c", keep_alive(meta), "-"]),
        );
        let mut command = Vec::new();
        if !over {
            let own = |k: &str, image: &str| match config.get(k) {
                Some(v) if !v.is_null() => texts(Some(v)),
                _ => texts(details["Config"].get(image)),
            };
            command = own("entrypoint", "Entrypoint");
            command.extend(own("command", "Cmd"));
        }
        s.insert("command".into(), json!(command));
    }
    let mut out = json!({ "services": { service: escape_compose(&Value::Object(s)) } });
    if !volumes.is_empty() {
        out["volumes"] = Value::Object(volumes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_json_with_comments() {
        let v = parse("\u{feff}// top\n{ \"image\": \"a//b\", /* x */ \"forwardPorts\": [1, 2, // last\n ], // end\n}").unwrap();
        assert_eq!(v, json!({"image": "a//b", "forwardPorts": [1, 2]}));
        assert!(parse("[]").is_err());
    }

    #[test]
    fn finds_configurations() {
        let dir = std::env::temp_dir().join(format!("nex-devc-find-{}", std::process::id()));
        for f in [
            ".devcontainer/devcontainer.json",
            ".devcontainer/b/devcontainer.json",
            ".devcontainer/a/devcontainer.json",
            ".devcontainer.json",
        ] {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "{}").unwrap();
        }
        let found: Vec<String> = find(&dir)
            .iter()
            .map(|p| {
                p.strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(
            found,
            [
                ".devcontainer/devcontainer.json",
                ".devcontainer.json",
                ".devcontainer/a/devcontainer.json",
                ".devcontainer/b/devcontainer.json",
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn variables() {
        let v = Vars {
            local_folder: r"C:\src\my app",
            container_folder: "/workspaces/my app",
            id: "abc",
            env: &|k| (k == "HOME").then(|| "/home/me".to_string()),
        };
        for (text, want) in [
            ("${localEnv:HOME}/x", "/home/me/x"),
            ("${localEnv:NO}", ""),
            ("${localEnv:NO:a:b}", "a:b"),
            ("${localWorkspaceFolderBasename}", "my app"),
            (
                "${containerWorkspaceFolder}/d-${devcontainerId}",
                "/workspaces/my app/d-abc",
            ),
            (
                "${containerEnv:PATH}:/x ${other} ${open",
                "${containerEnv:PATH}:/x ${other} ${open",
            ),
        ] {
            assert_eq!(v.fill_str(text), want);
        }
        assert_eq!(
            v.fill(&json!({"a": ["${devcontainerId}", 1]})),
            json!({"a": ["abc", 1]})
        );
    }

    #[test]
    fn ids_and_names() {
        let a = id("/src/app", "/src/app/.devcontainer/devcontainer.json");
        assert_eq!(a.len(), 52);
        assert!(a.starts_with(['0', '1']));
        assert_ne!(a, id("/src/b", "/src/app/.devcontainer/devcontainer.json"));
        let n = container_name(r"C:\src\My App!", "x");
        assert!(
            n.starts_with("nex-my-app-") && n.len() == "nex-my-app-".len() + 8,
            "{n}"
        );
        assert!(container_name("/", "x").starts_with("nex-folder-"));
        assert!(nex_core::ssh::Server::container(nex_core::ssh::Kind::Docker, &n).is_some());
    }

    #[test]
    fn workspaces() {
        let w = workspace(
            &json!({}),
            Path::new("/src/repo/sub"),
            Path::new("/src/repo"),
        );
        assert_eq!(
            w.mount.as_deref(),
            Some("type=bind,source=/src/repo,target=/workspaces/repo")
        );
        assert_eq!(w.folder, "/workspaces/repo/sub");
        let w = workspace(&json!({}), Path::new("/a,b"), Path::new("/a,b"));
        assert_eq!(
            w.mount.as_deref(),
            Some("type=bind,\"source=/a,b\",\"target=/workspaces/a,b\"")
        );
        let cfg =
            json!({"workspaceMount": "source=x,target=/w,type=volume", "workspaceFolder": "/w/"});
        let w = workspace(&cfg, Path::new("/s"), Path::new("/s"));
        assert_eq!((w.folder.as_str(), w.mount.is_some()), ("/w", true));
        let w = workspace(
            &json!({"dockerComposeFile": "c.yml"}),
            Path::new("/s"),
            Path::new("/s"),
        );
        assert_eq!((w.folder.as_str(), w.mount), ("/", None));
        assert_eq!(plain_path(Path::new(r"\\?\C:\x")), r"C:\x");
        assert_eq!(plain_path(Path::new(r"\\?\UNC\srv\x")), r"\\srv\x");
    }

    fn sample() -> (Vec<Value>, Workspace) {
        let meta = vec![
            json!({"remoteUser": "vscode", "containerEnv": {"PATH": "/x:${PATH}"}}),
            json!({"id": "docker", "privileged": true, "entrypoint": "/init.sh",
                   "mounts": [{"type": "volume", "source": "lib", "target": "/var/lib/docker"}]}),
            json!({"capAdd": ["SYS_PTRACE"], "containerEnv": {"A": "$1"},
                   "mounts": ["source=mine,target=/var/lib/docker,type=volume", "type=bind,src=/h,dst=/c,readonly"]}),
        ];
        let place = workspace(&json!({}), Path::new("/s/app"), Path::new("/s/app"));
        (meta, place)
    }

    const LABELS: Labels = Labels {
        folder: "/s/app",
        config: "/s/app/.devcontainer.json",
        name: "App",
        hash: "h",
    };

    #[test]
    fn docker_run() {
        let (meta, place) = sample();
        let details = json!({"Config": {"Entrypoint": ["/e"], "Cmd": ["c", "d"]}});
        let cfg = json!({"runArgs": ["--network=host"], "appPort": [3000, "80:80"]});
        let args = |cfg: &Value, meta: &[Value]| {
            run_args("n", cfg, meta, &place, &LABELS, "img", &details, &[])
        };
        let a = args(&cfg, &meta);
        let line = a.join(" ");
        for want in [
            "run -d --name n -l devcontainer.local_folder=/s/app",
            "--mount type=bind,source=/s/app,target=/workspaces/app",
            "--mount source=mine,target=/var/lib/docker,type=volume",
            "--mount type=bind,source=/h,target=/c,readonly",
            "-e A=$1",
            "--privileged --cap-add SYS_PTRACE",
            "-p 127.0.0.1:3000:3000 -p 80:80 --network=host --entrypoint /bin/sh img -c",
        ] {
            assert!(line.contains(want), "{want}\n{line}");
        }
        assert!(
            !line.contains("source=lib") && !line.contains("PATH=/x"),
            "{line}"
        );
        assert!(a[a.len() - 2].contains("/init.sh\nexec \"$@\"") && a.last().unwrap() == "-");
        // the image's own command, and a name of the user's
        let mut own = meta.clone();
        own.push(json!({"overrideCommand": false}));
        let a = args(&json!({"runArgs": ["--name", "mine"]}), &own);
        assert_eq!(a[a.len() - 4..], ["-", "/e", "c", "d"]);
        assert!(!a.contains(&"n".to_string()));
    }

    #[test]
    fn compose() {
        let (meta, place) = sample();
        let service = json!({"command": ["sleep", "infinity"]});
        let details = json!({"Config": {"Entrypoint": ["/e"], "Cmd": ["c"]}});
        let o = compose_override("web", &service, &meta, &place, &LABELS, Some("x"), &details);
        let s = &o["services"]["web"];
        assert_eq!(s["image"], "x");
        assert_eq!(s["environment"]["A"], "$$1");
        assert_eq!(s["command"], json!(["/e", "sleep", "infinity"]));
        assert!(s["entrypoint"][2]
            .as_str()
            .unwrap()
            .contains("exec \"$$@\""));
        assert_eq!(o["volumes"], json!({"mine": {"name": "mine"}}));
        assert_eq!(s["volumes"][1]["read_only"], true);
        // nothing to run before it: the service is left as it is
        let o = compose_override("web", &service, &[], &place, &LABELS, None, &details);
        let s = o["services"]["web"].as_object().unwrap();
        assert_eq!(s.keys().collect::<Vec<_>>(), ["labels"]);
    }

    #[test]
    fn metadata_kept() {
        let cfg = json!({"id": "x", "image": "i", "remoteUser": "u", "containerEnv": {"A": "1"}});
        assert_eq!(
            pick(&cfg, false),
            json!({"remoteUser": "u", "containerEnv": {"A": "1"}})
        );
        assert_eq!(pick(&cfg, true), json!({"id": "x", "remoteUser": "u"}));
    }
}
