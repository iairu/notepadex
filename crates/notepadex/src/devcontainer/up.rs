//! Brings a dev container up, on a thread of its own: finds the one made
//! before, or builds the image, adds the features, runs the container (or
//! the Compose project) and the commands of devcontainer.json. What it
//! does and what the programs say goes to the log. All of it is done on the
//! computer the folder is on (`host.rs`).

use super::config::{self, text, texts, Labels, Vars};
use super::features;
use super::host::{cache_dir, Host};
use nex_core::container::{self, inspect, metadata};
use nex_core::ssh::{Kind, Server};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

pub enum Event {
    /// A line of the log; `step`: one of ours, not of a program.
    Log { text: String, step: bool },
    /// The folder can be opened: `folder` of the container.
    Ready { server: Server, folder: String },
    /// The container is one made before, from other files than those now.
    Outdated,
    /// All is done, or it stopped with an error.
    Done(Result<(), String>),
}

#[derive(Clone)]
pub struct Request {
    /// The SSH server the folder is on; none: this computer.
    pub via: Option<Server>,
    pub folder: PathBuf,
    pub config: PathBuf,
    /// Make the container anew.
    pub rebuild: bool,
}

pub struct Up {
    pub req: Request,
    pub tx: Sender<Event>,
    pub ctx: Option<egui::Context>,
    pub cancel: Arc<AtomicBool>,
}

const CANCELLED: &str = "Cancelled";

/// The container engine that answers: Docker, else Podman.
pub fn find_engine(host: &Host) -> Result<Kind, String> {
    let ask = |k| host.run_engine(k, &["version", "--format", "{{.Server.Version}}"]);
    let docker = match ask(Kind::Docker) {
        Ok(_) => return Ok(Kind::Docker),
        Err(e) => e,
    };
    if ask(Kind::Podman).is_ok() {
        return Ok(Kind::Podman);
    }
    Err(match &host.via {
        Some(via) if nex_core::ssh::which(via, "docker").is_none() => format!(
            "Docker does not answer on {via}: it was not found there. Install Docker or Podman on the server.\n{docker}"
        ),
        Some(via) => format!(
            "Docker does not answer on {via}. Is it running, and may your user there use it?\n{docker}"
        ),
        None if docker.contains("was not found") => docker,
        None => format!("Docker does not answer. Is it running?\n{docker}"),
    })
}

/// An image's name with its registry for Podman, which does not take
/// Docker Hub for granted.
fn full_name(host: &Host, kind: Kind, image: &str) -> String {
    let first = image.split('/').next().unwrap_or("");
    let hosted = image.contains('/') && (first.contains(['.', ':']) || first == "localhost");
    // an image made here has its name in Podman too
    if kind != Kind::Podman || hosted || host.run_engine(kind, &["image", "exists", image]).is_ok()
    {
        image.to_string()
    } else if image.contains('/') {
        format!("docker.io/{image}")
    } else {
        format!("docker.io/library/{image}")
    }
}

/// The files a container is made from, as one hash.
fn hash_of(host: &Host, config: &Path, cfg: &Value) -> String {
    let dir = config.parent().unwrap_or(Path::new("."));
    let mut files = vec![config.to_path_buf()];
    files.extend(dockerfile(cfg).map(|d| host.join(dir, d)));
    files.extend(
        texts(cfg.get("dockerComposeFile"))
            .iter()
            .map(|f| host.join(dir, f)),
    );
    let data: Vec<Vec<u8>> = files
        .iter()
        .map(|f| host.read(f).unwrap_or_default())
        .collect();
    let parts: Vec<&[u8]> = data.iter().map(Vec::as_slice).collect();
    config::short_hash(&parts, 16)
}

fn dockerfile(cfg: &Value) -> Option<&str> {
    cfg.get("build")
        .and_then(|b| text(b, "dockerfile").or_else(|| text(b, "dockerFile")))
        .or_else(|| text(cfg, "dockerFile"))
}

/// Terminal colours out of a line.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                while it.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
            }
        } else if c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out.trim_end().to_string()
}

/// How to stop a container and what it was made as.
struct Made {
    server: Server,
    created: bool,
    started: bool,
}

/// The steps of the lifecycle, in their order.
const STAGES: &[&str] = &[
    "onCreateCommand",
    "updateContentCommand",
    "postCreateCommand",
    "postStartCommand",
    "postAttachCommand",
];

impl Up {
    fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    fn step(&self, text: impl Into<String>) {
        self.send(Event::Log {
            text: text.into(),
            step: true,
        });
    }

    fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }

    /// Runs a program, its output in the log: what it printed, or the end
    /// of what it said when it failed.
    fn run(&self, mut cmd: Command) -> Result<String, String> {
        self.check()?;
        let name = match &self.req.via {
            Some(via) => format!("The command on {via}"),
            None => Path::new(cmd.get_program())
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{name} could not start: {e}"))?;
        let (tx, rx) = channel::<(bool, String)>();
        let streams: [(bool, Box<dyn Read + Send>); 2] = [
            (true, Box::new(child.stdout.take().expect("stdout"))),
            (false, Box::new(child.stderr.take().expect("stderr"))),
        ];
        for (out, stream) in streams {
            let tx = tx.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                let mut r = std::io::BufReader::new(stream);
                let mut line = Vec::new();
                while matches!(r.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    if tx.send((out, text)).is_err() {
                        return;
                    }
                    line.clear();
                }
            });
        }
        drop(tx);
        let mut stdout = String::new();
        let mut last: Vec<String> = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((out, line)) => {
                    if out {
                        stdout.push_str(&line);
                    }
                    // a progress bar redraws its line: the last state
                    let shown = plain(line.trim_end().rsplit('\r').next().unwrap_or(""));
                    if !shown.is_empty() {
                        last.push(shown.clone());
                        if last.len() > 12 {
                            last.remove(0);
                        }
                        self.send(Event::Log {
                            text: shown,
                            step: false,
                        });
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.check().is_err() {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(CANCELLED.into());
                    }
                    // a program left in the background may hold the pipes
                    if let Ok(Some(_)) = child.try_wait() {
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        // what came between the last look and its end
        while let Ok((out, line)) = rx.recv_timeout(Duration::from_millis(50)) {
            if out {
                stdout.push_str(&line);
            }
            last.push(plain(&line));
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        self.check()?;
        if status.success() {
            Ok(stdout)
        } else {
            let from = last.len().saturating_sub(12);
            Err(format!(
                "{name} failed ({status})\n{}",
                last[from..].join("\n")
            ))
        }
    }

    fn engine<S: AsRef<str>>(&self, host: &Host, kind: Kind, args: &[S]) -> Result<String, String> {
        self.run(host.engine(kind, args))
    }

    /// The whole of it.
    pub fn work(self) {
        let result = self.up();
        self.send(Event::Done(result));
    }

    fn up(&self) -> Result<(), String> {
        if let Some(via) = &self.req.via {
            self.step(crate::said!("Connecting to {via}"));
        }
        let host = &Host::reach(self.req.via.as_ref())?;
        self.check()?;
        let folder = host.canonicalize(&self.req.folder)?;
        let config = host.canonicalize(&self.req.config)?;
        let local = config::plain_path(&folder);
        let config_path = config::plain_path(&config);
        let raw = config::parse(&String::from_utf8_lossy(&host.read(&config)?))
            .map_err(|e| format!("{config_path}: {e}"))?;
        let kind = find_engine(host)?;
        self.step(format!(
            "Using {} of {} and {config_path}",
            container::engine_name(kind),
            host.name()
        ));

        // the variables; the container's folder may use the others itself
        let env = |k: &str| host.env(k);
        let id = config::id(&local, &config_path);
        let root = host.git_root(&folder);
        let vars = |container_folder| Vars {
            local_folder: &local,
            container_folder,
            id: &id,
            env: &env,
        };
        let place = config::workspace(&vars("").fill(&raw), &folder, &root);
        let cfg = vars(&place.folder).fill(&raw);
        let place = config::workspace(&cfg, &folder, &root);
        let hash = hash_of(host, &config, &raw);
        let labels = Labels {
            folder: &local,
            config: &config_path,
            name: text(&cfg, "name").unwrap_or(""),
            hash: &hash,
        };

        let old = self.existing(host, kind, &local, &config_path)?;
        let made = match &old {
            Some((name, labels, running)) if !self.req.rebuild => {
                let server = named(host, kind, name)?;
                self.step(crate::said!("Opening container {name}"));
                container::allow_start(&server);
                if labels[container::LABEL_HASH]
                    .as_str()
                    .is_some_and(|h| h != hash)
                {
                    self.send(Event::Outdated);
                }
                Made {
                    server,
                    created: false,
                    started: !running,
                }
            }
            _ => {
                self.initialize(host, &cfg, &folder)?;
                let old = old.as_ref().map(|(n, _, _)| n.as_str());
                let server = if cfg.get("dockerComposeFile").is_some() {
                    self.compose(host, kind, &cfg, &config, &place, &labels, old)?
                } else {
                    self.single(host, kind, &cfg, &config, &place, &labels, old)?
                };
                container::allow_start(&server);
                nex_core::ssh::forget(&server);
                let v = inspect(&server)?;
                let l = &v["Config"]["Labels"];
                let meta = metadata(l[container::LABEL_METADATA].as_str());
                container::started(&server, container::stop_args(&server.host, &meta, l));
                Made {
                    server,
                    created: true,
                    started: true,
                }
            }
        };
        self.lifecycle(host, &made, &place)
    }

    /// The container made for this folder and configuration before: its
    /// name, labels and whether it runs.
    fn existing(
        &self,
        host: &Host,
        kind: Kind,
        folder: &str,
        config: &str,
    ) -> Result<Option<(String, Value, bool)>, String> {
        let filter = format!("label={}", container::LABEL_FOLDER);
        let ids = host.run_engine(kind, &["ps", "-aq", "--filter", &filter])?;
        let ids: Vec<&str> = ids.split_whitespace().collect();
        if ids.is_empty() {
            return Ok(None);
        }
        let mut args = vec!["container", "inspect"];
        args.extend(ids);
        // one that went away meanwhile fails it
        let list: Value = host
            .run_engine(kind, &args)
            .ok()
            .and_then(|o| serde_json::from_str(&o).ok())
            .unwrap_or_default();
        // Windows does not tell c:\ from C:\, and VS Code writes the first
        let same = |a: &str, b: &str| {
            if host.windows() {
                a.eq_ignore_ascii_case(b)
            } else {
                a == b
            }
        };
        Ok(list.as_array().into_iter().flatten().find_map(|c| {
            let labels = &c["Config"]["Labels"];
            let of = |k: &str| labels[k].as_str();
            let mine = of(container::LABEL_FOLDER).is_some_and(|f| same(f, folder))
                && of(container::LABEL_CONFIG).is_none_or(|f| same(f, config));
            mine.then(|| {
                (
                    c["Name"]
                        .as_str()
                        .unwrap_or("")
                        .trim_start_matches('/')
                        .to_string(),
                    labels.clone(),
                    c["State"]["Running"].as_bool() == Some(true),
                )
            })
        }))
    }

    /// `initializeCommand`, on the computer the folder is on.
    fn initialize(&self, host: &Host, cfg: &Value, folder: &Path) -> Result<(), String> {
        for (name, cmd) in host_commands(cfg.get("initializeCommand"), host.windows()) {
            self.step(format!(
                "Running initializeCommand{} on {}",
                if name.is_empty() {
                    String::new()
                } else {
                    format!(" ({name})")
                },
                host.name()
            ));
            self.run(host.program(&cmd, folder))
                .map_err(|e| format!("initializeCommand: {e}"))?;
        }
        Ok(())
    }

    fn image_details(&self, host: &Host, kind: Kind, image: &str) -> Result<Value, String> {
        host.run_engine(kind, &["image", "inspect", image])
            .and_then(|o| {
                serde_json::from_str::<Value>(&o)
                    .ok()
                    .and_then(|v| v.get(0).cloned())
                    .ok_or_else(|| crate::said!("{image}: no details"))
            })
    }

    /// Fetches `image` unless it is here.
    fn pull(&self, host: &Host, kind: Kind, image: &str) -> Result<Value, String> {
        if let Ok(d) = self.image_details(host, kind, image) {
            return Ok(d);
        }
        self.step(crate::said!("Pulling {image}"));
        self.engine(host, kind, &["pull", image])?;
        self.image_details(host, kind, image)
    }

    /// The image `base` with the features of the configuration on it: its
    /// name (`base` without any), and the whole metadata.
    #[allow(clippy::too_many_arguments)]
    fn with_features(
        &self,
        host: &Host,
        kind: Kind,
        cfg: &Value,
        config: &Path,
        base: &str,
        details: &Value,
        tag: &str,
    ) -> Result<(String, Vec<Value>), String> {
        let mut meta = metadata(details["Config"]["Labels"][container::LABEL_METADATA].as_str());
        let own = config::pick(cfg, false);
        let wanted = cfg
            .get("features")
            .and_then(Value::as_object)
            .filter(|m| !m.is_empty());
        let Some(wanted) = wanted else {
            meta.push(own);
            return Ok((base.to_string(), meta));
        };
        let cache = cache_dir().join("features");
        let list = features::resolve(
            wanted,
            &texts(cfg.get("overrideFeatureInstallOrder")),
            &|dir| {
                let config_dir = config.parent().unwrap_or(Path::new("."));
                host.folder_here(&host.join(config_dir, dir), &cache)
            },
            &cache,
            &|line| self.step(line),
        )?;
        self.check()?;
        meta.extend(features::metadata(&list));
        meta.push(own);
        let user = details["Config"]["User"].as_str().unwrap_or("");
        let container_user = container::last_text(&meta, "containerUser")
            .or_else(|| Some(user.to_string()).filter(|u| !u.is_empty()))
            .unwrap_or_else(|| "root".into());
        // `user:group` of an image
        let container_user = container_user.split(':').next().unwrap_or("root");
        let remote_user =
            container::last_text(&meta, "remoteUser").unwrap_or_else(|| container_user.into());
        let dir = cache_dir().join("builds").join(tag);
        features::write_build(&list, base, user, &remote_user, container_user, &dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        self.step(crate::said!("Installing {} features", list.len()));
        let image = format!("{tag}-features");
        let built = host.send_folder(&dir, tag).and_then(|sent| {
            let context = sent.to_string_lossy();
            let built = self.engine(host, kind, &["build", "-t", &image, &context]);
            host.drop_folder(&sent);
            built
        });
        let _ = std::fs::remove_dir_all(&dir);
        built?;
        Ok((image, meta))
    }

    /// A configuration with an image or a Dockerfile.
    #[allow(clippy::too_many_arguments)]
    fn single(
        &self,
        host: &Host,
        kind: Kind,
        cfg: &Value,
        config: &Path,
        place: &config::Workspace,
        labels: &Labels,
        old: Option<&str>,
    ) -> Result<Server, String> {
        let dir = config.parent().unwrap_or(Path::new("."));
        let default_name = config::container_name(labels.folder, labels.config);
        let base = if let Some(file) = dockerfile(cfg) {
            let empty = Value::Null;
            let build = cfg.get("build").unwrap_or(&empty);
            let file = host.join(dir, file);
            // the context is said from the configuration's folder
            let context = text(build, "context")
                .or_else(|| text(cfg, "context"))
                .map(|c| host.join(dir, c))
                .unwrap_or_else(|| dir.to_path_buf());
            let mut a: Vec<String> = vec![
                "build".into(),
                "-t".into(),
                default_name.clone(),
                "-f".into(),
                config::plain_path(&file),
            ];
            if let Some(args) = build.get("args").and_then(Value::as_object) {
                for (k, v) in args {
                    let v = v
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string());
                    a.extend(["--build-arg".into(), format!("{k}={v}")]);
                }
            }
            if let Some(t) = text(build, "target") {
                a.extend(["--target".into(), t.to_string()]);
            }
            for c in texts(build.get("cacheFrom")) {
                a.extend(["--cache-from".into(), c]);
            }
            a.extend(texts(build.get("options")));
            a.push(config::plain_path(&context));
            self.step(crate::said!("Building {}", file.display()));
            self.engine(host, kind, &a)?;
            default_name.clone()
        } else {
            let image = text(cfg, "image")
                .ok_or("devcontainer.json names no image, Dockerfile or Compose file")?;
            full_name(host, kind, image)
        };
        let details = self.pull(host, kind, &base)?;
        let (image, meta) =
            self.with_features(host, kind, cfg, config, &base, &details, &default_name)?;

        // the old one goes when the new image is there
        if let Some(old) = old {
            self.step(crate::said!("Removing container {old}"));
            self.engine(host, kind, &["rm", "-f", old])?;
        }
        let name = old.unwrap_or(&default_name);
        let remote_user = container::last_text(&meta, "remoteUser")
            .or_else(|| container::last_text(&meta, "containerUser"))
            .or_else(|| text(&details["Config"], "User").map(str::to_string))
            .unwrap_or_else(|| "root".into());
        let mut more: Vec<String> = Vec::new();
        if kind == Kind::Podman && host.linux() {
            // rootless Podman: this user is the same one inside
            more.extend(["--security-opt".into(), "label=disable".into()]);
            if remote_user != "root" && host.ids().is_some_and(|(u, _)| u != 0) {
                more.push("--userns=keep-id".into());
                // its own entry for that user would hold the number that
                // `same_user` gives the container's
                more.push("--passwd=false".into());
            }
        }
        self.step("Starting the container");
        let args = config::run_args(name, cfg, &meta, place, labels, &image, &details, &more);
        let out = self.engine(host, kind, &args)?;
        let id = out.trim().lines().last().unwrap_or("").to_string();
        let real = inspect(&named(host, kind, &id)?)?["Name"]
            .as_str()
            .unwrap_or(name)
            .trim_start_matches('/')
            .to_string();
        let server = named(host, kind, &real)?;
        self.same_user(host, &server, &meta, &remote_user);
        Ok(server)
    }

    /// A configuration with Docker Compose files.
    #[allow(clippy::too_many_arguments)]
    fn compose(
        &self,
        host: &Host,
        kind: Kind,
        cfg: &Value,
        config: &Path,
        place: &config::Workspace,
        labels: &Labels,
        old: Option<&str>,
    ) -> Result<Server, String> {
        let dir = config.parent().unwrap_or(Path::new("."));
        let service = text(cfg, "service")
            .ok_or("devcontainer.json names no \"service\" of its Compose file")?;
        let files: Vec<PathBuf> = texts(cfg.get("dockerComposeFile"))
            .iter()
            .map(|f| host.join(dir, f))
            .collect();
        let first = files.first().ok_or("dockerComposeFile is empty")?;
        let mut base: Vec<String> = vec!["compose".into()];
        for f in &files {
            base.extend(["-f".into(), config::plain_path(f)]);
        }
        let with = |base: &[String], more: &[&str]| -> Vec<String> {
            let mut a = base.to_vec();
            a.extend(more.iter().map(|s| s.to_string()));
            a
        };
        let read = |base: &[String]| -> Result<Value, String> {
            let a = with(base, &["config", "--format", "json"]);
            let a: Vec<&str> = a.iter().map(String::as_str).collect();
            let out = host.run_engine(kind, &a)?;
            serde_json::from_str(&out).map_err(|e| format!("The Compose files: {e}"))
        };
        let mut project = read(&base)?;
        // every project that keeps its files in .devcontainer would be
        // "devcontainer": name it by the folder above, as VS Code does
        let in_dir = host
            .canonicalize(first)
            .ok()
            .and_then(|f| Some(f.parent()?.to_path_buf()))
            .filter(|d| d.file_name().is_some_and(|n| n == ".devcontainer"));
        if let (Some("devcontainer"), Some(d)) = (text(&project, "name"), in_dir) {
            let above = d
                .parent()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let name: String = format!("{above}_devcontainer")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || "-_".contains(*c))
                .collect();
            let name = name.trim_start_matches(['-', '_']).to_string();
            base.splice(1..1, ["-p".into(), name]);
            project = read(&base)?;
        }
        let name = text(&project, "name").unwrap_or_default().to_string();
        let of = &project["services"][service];
        if of.is_null() {
            return Err(format!("The Compose files have no service \"{service}\""));
        }
        let image = text(of, "image")
            .map(str::to_string)
            .unwrap_or_else(|| format!("{name}-{service}"));
        if of.get("build").is_some_and(|b| !b.is_null()) {
            self.step(crate::said!("Building service {service}"));
            self.engine(host, kind, &with(&base, &["build", service]))?;
        }
        let details = self.pull(host, kind, &image)?;
        let tag = config::container_name(labels.folder, labels.config);
        let (built, meta) = self.with_features(host, kind, cfg, config, &image, &details, &tag)?;
        let over = config::compose_override(
            service,
            of,
            &meta,
            place,
            labels,
            (built != image).then_some(built.as_str()),
            &details,
        );
        let file = host.write_cached("compose", &format!("{tag}.yml"), &format!("{over:#}"))?;
        base.extend(["-f".into(), config::plain_path(&file)]);
        self.step("Starting the services");
        let mut a = with(&base, &["up", "-d"]);
        if old.is_some() {
            a.push("--force-recreate".into());
        }
        let run = texts(cfg.get("runServices"));
        if !run.is_empty() {
            a.extend(run.iter().filter(|s| *s != service).cloned());
            a.push(service.to_string());
        }
        self.engine(host, kind, &a)?;
        let find = |more: &str| {
            host.run_engine(
                kind,
                &[
                    "ps",
                    "-q",
                    more,
                    "--filter",
                    &format!("label=com.docker.compose.project={name}"),
                    "--filter",
                    &format!("label=com.docker.compose.service={service}"),
                ],
            )
        };
        let id = find("--no-trunc")?;
        let id = id
            .split_whitespace()
            .next()
            .ok_or_else(|| {
                format!("Service {service} started and ended at once. Give it a command that keeps running, or set \"overrideCommand\": true in devcontainer.json.")
            })?
            .to_string();
        let v = inspect(&named(host, kind, &id)?)?;
        let real = v["Name"].as_str().unwrap_or("").trim_start_matches('/');
        let server = named(host, kind, real)?;
        let user = container::last_text(&meta, "remoteUser")
            .or_else(|| text(&v["Config"], "User").map(str::to_string))
            .unwrap_or_else(|| "root".into());
        self.same_user(host, &server, &meta, &user);
        Ok(server)
    }

    /// `updateRemoteUserUID`: on Linux the files mounted in belong to the
    /// host's user, so the container's gets the same numbers.
    fn same_user(&self, host: &Host, server: &Server, meta: &[Value], user: &str) {
        let wanted = config::last_bool(meta, "updateRemoteUserUID") != Some(false);
        let user = user.split(':').next().unwrap_or("");
        if !host.linux() || !wanted || ["", "root", "0"].contains(&user) {
            return;
        }
        let Some((uid, gid)) = host.ids().filter(|(u, _)| *u != 0) else {
            return;
        };
        let script = uid_script(user, uid, gid);
        let args = container::exec_as(server, "root", &script);
        if let Err(e) = self.engine(host, server.kind, &args) {
            self.step(format!(
                "The user {user} keeps its own number, so files may not be writable: {e}"
            ));
        }
    }

    /// Runs `script` in the container, as its user, in the log.
    fn inside(&self, server: &Server, folder: &str, script: &str) -> Result<String, String> {
        self.run(nex_core::ssh::command(
            server,
            &nex_core::ssh::in_dir(folder, script),
        ))
    }

    /// The commands of devcontainer.json for a container that was made,
    /// started or only opened. The folder opens after the one of
    /// `waitFor`; the others go on meanwhile.
    fn lifecycle(&self, host: &Host, made: &Made, place: &config::Workspace) -> Result<(), String> {
        let server = &made.server;
        // one that was stopped is started here, with its postStartCommand
        let info = container::info(server)?;
        let v = inspect(server)?;
        let meta = metadata(v["Config"]["Labels"][container::LABEL_METADATA].as_str());
        let folder = if info.workspace.is_empty() {
            place.folder.clone()
        } else {
            info.workspace.clone()
        };
        if self.inside(server, &folder, "true").is_err() {
            return Err(format!(
                "The container has no folder {folder}: check workspaceFolder and the mounts of devcontainer.json"
            ));
        }
        if made.created {
            let _ = self.inside(server, "", &git_script(host, &place.root, &folder));
        }
        let first = match (made.created, made.started) {
            (true, _) => 0,
            // `info` ran it
            (false, _) => 4,
        };
        let wait = container::last_text(&meta, "waitFor")
            .and_then(|w| STAGES.iter().position(|s| *s == w))
            .unwrap_or(1);
        let ready = || {
            self.send(Event::Ready {
                server: server.clone(),
                folder: folder.clone(),
            })
        };
        let mut open = false;
        let mut result = Ok(());
        for (i, stage) in STAGES.iter().enumerate().skip(first) {
            if i > wait && !open {
                ready();
                open = true;
            }
            for command in meta.iter().filter_map(|m| m.get(*stage)) {
                result = self.stage(server, &folder, stage, command);
                if result.is_err() {
                    break;
                }
            }
            if result.is_err() {
                break;
            }
        }
        // a command that failed leaves a container to look into
        if !open && !self.cancel.load(Ordering::Relaxed) {
            ready();
        }
        if made.created {
            // the commands may have installed programs and changed profiles
            container::forget(server);
            let _ = container::info(server);
        }
        result
    }

    /// One command of the lifecycle; several with names run at once.
    fn stage(
        &self,
        server: &Server,
        folder: &str,
        stage: &str,
        command: &Value,
    ) -> Result<(), String> {
        let scripts = container::scripts(command);
        std::thread::scope(|s| {
            let runs: Vec<_> = scripts
                .iter()
                .map(|(name, script)| {
                    let what = if name.is_empty() {
                        stage.to_string()
                    } else {
                        format!("{stage} ({name})")
                    };
                    self.step(crate::said!("Running {what}: {script}"));
                    s.spawn(move || {
                        self.inside(server, folder, script)
                            .map(|_| ())
                            .map_err(|e| {
                                if e == CANCELLED {
                                    e
                                } else {
                                    format!("{what}: {e}")
                                }
                            })
                    })
                })
                .collect();
            runs.into_iter()
                .map(|r| r.join().unwrap_or_else(|_| Err("stopped".into())))
                .fold(Ok(()), Result::and)
        })
    }
}

/// Container `name` of the host.
fn named(host: &Host, kind: Kind, name: &str) -> Result<Server, String> {
    Server::container(kind, name)
        .map(|s| s.on(host.via.as_ref()))
        .ok_or_else(|| "a container without a name".into())
}

/// `initializeCommand` as programs of the host, one with Windows or not.
pub fn host_commands(v: Option<&Value>, windows: bool) -> Vec<(String, Vec<String>)> {
    let one = |v: &Value| match v {
        Value::String(s) if !s.trim().is_empty() => Some(if windows {
            vec!["cmd.exe".into(), "/C".into(), s.clone()]
        } else {
            vec!["/bin/sh".into(), "-c".into(), s.clone()]
        }),
        Value::Array(_) => Some(texts(Some(v))).filter(|a| !a.is_empty()),
        _ => None,
    };
    match v {
        Some(Value::Object(m)) => m
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), one(v)?)))
            .collect(),
        Some(v) => one(v).map(|c| (String::new(), c)).into_iter().collect(),
        None => Vec::new(),
    }
}

/// Gives `user` the numbers `uid` and `gid`, and its home folder to them.
fn uid_script(user: &str, uid: u32, gid: u32) -> String {
    let user = nex_core::ssh::quote(user);
    format!(
        r#"u={user}; line=$(awk -F: -v u="$u" '$1 == u || $3 == u {{ print; exit }}' /etc/passwd)
[ -n "$line" ] || exit 0
name=$(echo "$line" | cut -d: -f1); ou=$(echo "$line" | cut -d: -f3); og=$(echo "$line" | cut -d: -f4); home=$(echo "$line" | cut -d: -f6)
[ "$ou" = {uid} ] && [ "$og" = {gid} ] && exit 0
if [ "$ou" != {uid} ] && cut -d: -f3 /etc/passwd | grep -qx {uid}; then echo "another user has the number {uid}" >&2; exit 1; fi
g={gid}; if [ "$og" != {gid} ] && cut -d: -f3 /etc/group | grep -qx {gid}; then g=$og; fi
awk -F: -v OFS=: -v n="$name" -v g="$g" '$1 == n {{ $3 = {uid}; $4 = g }} {{ print }}' /etc/passwd > /tmp/.nex-passwd && cat /tmp/.nex-passwd > /etc/passwd
if [ "$g" != "$og" ]; then awk -F: -v OFS=: -v o="$og" -v g="$g" '$3 == o {{ $3 = g }} {{ print }}' /etc/group > /tmp/.nex-passwd && cat /tmp/.nex-passwd > /etc/group; fi
rm -f /tmp/.nex-passwd
if [ -d "$home" ] && [ "$home" != / ]; then chown -R {uid}:"$g" "$home"; fi
true"#
    )
}

/// Tells the container's git that the mounted folder is fine to use, and
/// who commits, when it does not know.
fn git_script(host: &Host, root: &str, folder: &str) -> String {
    use nex_core::ssh::quote;
    let mut s = String::from("command -v git >/dev/null 2>&1 || exit 0\n");
    let mut dirs = vec![root, folder];
    dirs.dedup();
    for d in dirs {
        s.push_str(&format!(
            "git config --global --get-all safe.directory | grep -qxF -- {0} || git config --global --add safe.directory {0}\n",
            quote(d)
        ));
    }
    for key in ["user.name", "user.email"] {
        if let Some(v) = host.git_config(key) {
            s.push_str(&format!(
                "git config --global {key} >/dev/null || git config --global {key} {}\n",
                quote(&v)
            ));
        }
    }
    s
}

/// The configuration as the log or a question shows it: what it is made
/// from, and what it does beyond the container, on server `via` or here.
pub fn summary(cfg: &Value, via: Option<&Server>) -> (String, Vec<String>) {
    let what = if let Some(i) = text(cfg, "image") {
        crate::said!("Image {i}")
    } else if let Some(d) = dockerfile(cfg) {
        crate::said!("Dockerfile {d}")
    } else if cfg.get("dockerComposeFile").is_some() {
        format!(
            "Compose service {} of {}",
            text(cfg, "service").unwrap_or("?"),
            texts(cfg.get("dockerComposeFile")).join(", ")
        )
    } else {
        "No image, Dockerfile or Compose file".into()
    };
    let host = super::host::name(via);
    let mut notes = Vec::new();
    let windows = via.is_none() && cfg!(windows);
    for (_, c) in host_commands(cfg.get("initializeCommand"), windows) {
        let line = match &c[..] {
            [_, flag, line] if flag == "-c" || flag == "/C" => line.clone(),
            all => all.join(" "),
        };
        notes.push(crate::said!("Runs on {host}: {line}"));
    }
    let args = texts(cfg.get("runArgs"));
    if cfg.get("privileged") == Some(&json!(true)) || args.iter().any(|a| a == "--privileged") {
        notes.push(format!(
            "Runs privileged: the container has full access to {host}"
        ));
    }
    for m in cfg
        .get("mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let m = m.as_str().map(str::to_string).unwrap_or(m.to_string());
        if m.contains("bind") {
            notes.push(crate::said!("Mounts from {host}: {m}"));
        }
    }
    if let Some(f) = cfg.get("features").and_then(Value::as_object) {
        for k in f.keys() {
            notes.push(crate::said!("Feature {k}"));
        }
    }
    (what, notes)
}
