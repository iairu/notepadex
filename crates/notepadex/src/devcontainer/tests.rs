//! Dev containers end to end, against the Docker (or Podman) of the
//! machine: run with `NOTEPADEX_DEVCONTAINER_TEST=1`. They fetch
//! `debian:12-slim`, `alpine:3.20` and a feature of ghcr.io.

use super::config;
use super::ports::Ports;
use super::up::{Event, Request, Up};
use nex_core::container;
use nex_core::ssh::{self, Server};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn wanted() -> bool {
    std::env::var_os("NOTEPADEX_DEVCONTAINER_TEST").is_some()
}

/// Writes file `path` in the container of `s`.
fn put(s: &mut crate::sftp::Session, path: &str, data: &[u8]) {
    let size = data.len() as u64;
    let sent = &mut |_| ();
    s.client.upload(path, size, &mut &*data, sent).unwrap();
}

struct Project {
    dir: PathBuf,
    made: Vec<Server>,
}

impl Drop for Project {
    fn drop(&mut self) {
        for s in &self.made {
            let _ = container::run_engine(s.via.as_deref(), s.kind, &["rm", "-f", "-v", &s.host]);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Project {
    fn new(name: &str, files: &[(&str, &str)]) -> Project {
        let dir = std::env::temp_dir().join(format!("nex-devc-{name}-{}", std::process::id()));
        for (f, text) in files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        Project {
            dir,
            made: Vec::new(),
        }
    }

    #[allow(clippy::type_complexity)]
    fn up(&mut self, rebuild: bool) -> (Result<(), String>, Option<(Server, String)>, Vec<String>) {
        let (tx, rx) = std::sync::mpsc::channel();
        Up {
            req: Request {
                via: None,
                folder: self.dir.clone(),
                config: config::find(&self.dir).remove(0),
                rebuild,
            },
            tx,
            ctx: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
        .work();
        let (mut result, mut ready, mut log) = (Err("no end".into()), None, Vec::new());
        for e in rx {
            match e {
                Event::Log { text, .. } => log.push(text),
                Event::Ready { server, folder } => {
                    self.made.push(server.clone());
                    ready = Some((server, folder));
                }
                Event::Outdated => log.push("OUTDATED".into()),
                Event::Done(r) => result = r,
            }
        }
        (result, ready, log)
    }

    fn up_ok(&mut self, rebuild: bool) -> (Server, String, Vec<String>) {
        let (result, ready, log) = self.up(rebuild);
        assert_eq!(result, Ok(()), "{}", log.join("\n"));
        let (server, folder) = ready.unwrap();
        (server, folder, log)
    }
}

/// What runs in a terminal of the container ends with the terminal, and
/// nothing else does.
fn terminal_hangs_up(s: &Server) {
    let sleeping = || {
        let all = "for p in /proc/[0-9]*; do tr '\\0' ' ' < $p/cmdline; echo; done 2>/dev/null";
        sh(s, &format!("({all}) | grep -c '^sleep 432' || true"))
    };
    let start = |script: &str| {
        crate::terminal::Session::program(
            &egui::Context::default(),
            None,
            Default::default(),
            &crate::terminal::remote_argv(s, script),
            &[],
            None,
        )
        .unwrap()
    };
    let wait = |count: &str| {
        for _ in 0..50 {
            if sleeping() == count {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        assert_eq!(sleeping(), count);
    };
    let mut task = start("sleep 4321; true");
    let other = start("exec sleep 4322");
    wait("2");
    task.kill();
    wait("1");
    drop(other);
    wait("0");
}

fn sh(s: &Server, script: &str) -> String {
    ssh::run(s, script)
        .unwrap_or_else(|e| panic!("{script}: {e}"))
        .trim()
        .to_string()
}

#[test]
fn image_with_a_feature() {
    if !wanted() {
        return;
    }
    let config = r#"{
        // a local feature makes the user
        "name": "Sample",
        "image": "debian:12-slim",
        "features": { "./user": { "greeting": "hi there" } },
        "remoteUser": "dev",
        "containerEnv": { "FROM_CONTAINER": "c" },
        "remoteEnv": { "FROM_REMOTE": "${containerEnv:FROM_CONTAINER}-r", "PATH": "${containerEnv:PATH}:/more" },
        "mounts": ["type=volume,source=nex-test-${devcontainerId},target=/data"],
        "forwardPorts": [39417],
        "onCreateCommand": "echo created >> /tmp/steps",
        "postCreateCommand": { "a": "echo one > /tmp/a", "b": ["sh", "-c", "echo two > /tmp/b"] },
        "postStartCommand": "echo started >> /tmp/steps", // last
    }"#;
    let mut p = Project::new(
        "image",
        &[
            (".devcontainer/devcontainer.json", config),
            (
                ".devcontainer/user/devcontainer-feature.json",
                r#"{"id":"user","version":"1.0.0","options":{"greeting":{"type":"string","default":"x"}},"containerEnv":{"PATH":"/opt/feature:${PATH}"}}"#,
            ),
            (
                ".devcontainer/user/install.sh",
                "#!/bin/sh\nset -e\nuseradd -m -s /bin/bash dev\necho \"$GREETING for $_REMOTE_USER\" > /etc/greeting\necho 'export FROM_PROFILE=p' >> /home/dev/.profile\nmkdir -p /opt/feature\nprintf '#!/bin/sh\\necho tool\\n' > /opt/feature/nex-tool\nchmod +x /opt/feature/nex-tool\n",
            ),
            ("src/main.txt", "hello\n"),
        ],
    );
    let (server, folder, _) = p.up_ok(false);
    let base = p.dir.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(folder, format!("/workspaces/{base}"));

    // the environment of commands: the user, the shell's profile, what the
    // image and the feature put on the PATH, remoteEnv
    assert_eq!(sh(&server, "id -un"), "dev");
    assert_eq!(sh(&server, "cat /etc/greeting"), "hi there for dev");
    assert_eq!(
        sh(
            &server,
            "echo $FROM_CONTAINER $FROM_REMOTE $FROM_PROFILE $SHELL"
        ),
        "c c-r p /bin/bash"
    );
    assert_eq!(
        ssh::which(&server, "nex-tool").as_deref(),
        Some("/opt/feature/nex-tool")
    );
    assert!(sh(&server, "echo $PATH").ends_with(":/more"));
    assert_eq!(
        sh(&server, "cat /tmp/a /tmp/b /tmp/steps"),
        "one\ntwo\ncreated\nstarted"
    );
    let info = container::cached(&server).unwrap();
    assert_eq!((info.name.as_str(), &info.workspace), ("Sample", &folder));

    // files
    let mut s = crate::sftp::connect(&server).unwrap();
    let list = crate::sftp::list_dir(&mut s, &folder).unwrap();
    assert!(list.contains(&("src".into(), true, false)), "{list:?}");
    let file = format!("{folder}/src/main.txt");
    assert_eq!(s.client.read_file(&file, 100).unwrap(), b"hello\n");
    assert!(s.client.read_file(&file, 2).is_err());
    let odd = "/tmp/it's a $file.bin";
    let big: Vec<u8> = (0..700_000u32).map(|i| (i * 7) as u8).collect();
    put(&mut s, odd, &big);
    assert_eq!(s.client.read_file(odd, 1 << 20).unwrap(), big);
    assert_eq!(s.client.stat(odd).unwrap().size, Some(700_000));
    let e = s.client.stat("/no/such").unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    assert!(s.client.read_dir("/no/such").is_err());
    sh(&server, "ln -s /nowhere /tmp/broken; ln -s /etc /tmp/etc");
    let tmp = s.client.read_dir("/tmp").unwrap();
    let of = |n: &str| tmp.iter().find(|e| e.name == n).unwrap().attrs;
    assert!(of("etc").is_dir() && of("broken").is_symlink());
    assert_eq!(s.client.realpath(".").unwrap(), "/home/dev");

    // on Linux the user has this computer's number, and may write here
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let uid = std::fs::metadata(&p.dir).unwrap().uid();
        if uid != 0 {
            assert_eq!(sh(&server, "id -u"), uid.to_string());
            let new = format!("{folder}/src/new.txt");
            put(&mut s, &new, b"made there\n");
            let made = std::fs::metadata(p.dir.join("src/new.txt")).unwrap();
            assert_eq!(made.uid(), uid);
        }
    }

    // a port on the container's localhost only
    sh(
        &server,
        "cat > /tmp/serve.pl <<'X'\nuse IO::Socket;my $s=IO::Socket::INET->new(LocalAddr=>'127.0.0.1',LocalPort=>39417,Listen=>5,ReuseAddr=>1) or die;while(my $c=$s->accept){my $l=<$c>;print $c \"got $l\";close $c}\nX\nnohup perl /tmp/serve.pl >/dev/null 2>&1 & sleep 1",
    );
    let mut ports = Ports::default();
    ports.start(&server, &info.forward_ports);
    let local = ports.open[&server][0].local;
    for _ in 0..2 {
        use std::io::{Read, Write};
        let mut c = std::net::TcpStream::connect(("127.0.0.1", local)).unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        c.write_all(b"ping\n").unwrap();
        let mut got = String::new();
        c.read_to_string(&mut got).unwrap();
        assert_eq!(got, "got ping\n");
    }

    // opened again: the same container
    let (again, _, log) = p.up_ok(false);
    assert_eq!(again, server);
    assert!(!log.contains(&"OUTDATED".to_string()));
    assert_eq!(sh(&server, "cat /tmp/steps"), "created\nstarted");

    terminal_hangs_up(&server);

    // stopped on purpose it stays so; opened, it starts and runs
    // postStartCommand
    container::stop(&server).unwrap();
    let e = ssh::run(&server, "true").unwrap_err();
    assert!(e.contains("is stopped"), "{e}");
    p.up_ok(false);
    assert_eq!(sh(&server, "cat /tmp/steps"), "created\nstarted\nstarted");

    // stopped by someone else: said, not started again
    container::run_engine(None, server.kind, &["stop", "-t", "0", &server.host]).unwrap();
    assert!(ssh::run(&server, "true").is_err());
    let e = ssh::run(&server, "true").unwrap_err();
    assert!(e.contains("is stopped"), "{e}");

    // a changed configuration is noticed, and a rebuild applies it under
    // the same name
    let changed = config.replace("\"c\"", "\"new\"");
    std::fs::write(p.dir.join(".devcontainer/devcontainer.json"), changed).unwrap();
    let (_, _, log) = p.up_ok(false);
    assert!(log.contains(&"OUTDATED".to_string()));
    let (rebuilt, _, _) = p.up_ok(true);
    assert_eq!(rebuilt, server);
    assert_eq!(
        sh(&server, "echo $FROM_REMOTE; cat /tmp/steps"),
        "new-r\ncreated\nstarted"
    );
    let volume = format!(
        "nex-test-{}",
        config::id(
            &config::plain_path(&std::fs::canonicalize(&p.dir).unwrap()),
            &config::plain_path(
                &std::fs::canonicalize(p.dir.join(".devcontainer/devcontainer.json")).unwrap()
            )
        )
    );
    let kind = server.kind;
    drop(p);
    container::run_engine(None, kind, &["volume", "rm", &volume]).unwrap();
    // gone altogether
    container::allow_start(&server);
    let e = ssh::run(&server, "true").unwrap_err();
    assert!(e.contains("does not exist any more"), "{e}");
}

/// A Dockerfile with git, arguments and a stage; the shell of BusyBox.
#[test]
fn dockerfile_and_git() {
    if !wanted() {
        return;
    }
    let mut p = Project::new(
        "docker file",
        &[
            (
                ".devcontainer.json",
                r#"{"build": {"dockerfile": "Dockerfile", "context": ".", "args": {"WHO": "me"}, "target": "one"},
                    "postCreateCommand": "false && true"}"#,
            ),
            (
                "Dockerfile",
                "FROM alpine:3.20 AS one\nARG WHO\nRUN echo $WHO > /who\nFROM one\nRUN echo no > /who\n",
            ),
            ("a b.txt", "x\n"),
        ],
    );
    // the command that fails is told, and the folder opens all the same
    let (result, ready, _) = p.up(false);
    let e = result.unwrap_err();
    assert!(e.starts_with("postCreateCommand: "), "{e}");
    let (server, folder) = ready.unwrap();
    assert_eq!(sh(&server, "cat /who; id -un"), "me\nroot");
    let mut s = crate::sftp::connect(&server).unwrap();
    let mut names: Vec<String> = s
        .client
        .read_dir(&folder)
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    names.sort();
    assert_eq!(names, [".devcontainer.json", "Dockerfile", "a b.txt"]);
    let file = format!("{folder}/a b.txt");
    put(&mut s, &file, b"changed\n");
    assert_eq!(std::fs::read(p.dir.join("a b.txt")).unwrap(), b"changed\n");
    terminal_hangs_up(&server);
}

#[test]
fn compose_project() {
    if !wanted() {
        return;
    }
    let mut p = Project::new(
        "compose",
        &[
            (
                ".devcontainer/devcontainer.json",
                r#"{"name": "Compose", "dockerComposeFile": "compose.yml", "service": "app",
                    "workspaceFolder": "/work", "containerEnv": {"A": "$b"},
                    "mounts": ["type=volume,source=nex-test-compose,target=/data"],
                    "forwardPorts": ["other:80"], "shutdownAction": "stopCompose"}"#,
            ),
            (
                ".devcontainer/compose.yml",
                "services:\n  app:\n    build:\n      context: .\n    command: sleep infinity\n    volumes:\n      - ..:/work\n  other:\n    image: alpine:3.20\n    command: sleep infinity\n",
            ),
            (".devcontainer/Dockerfile", "FROM alpine:3.20\nRUN echo built > /built\n"),
            ("file.txt", "x\n"),
        ],
    );
    let (server, folder, _) = p.up_ok(false);
    assert_eq!(folder, "/work");
    assert_eq!(
        sh(&server, "cat /built /work/file.txt; echo $A"),
        "built\nx\n$b"
    );
    let v = container::inspect(&server).unwrap();
    let project = v["Config"]["Labels"]["com.docker.compose.project"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(project.ends_with("_devcontainer"), "{project}");
    let running = |want: usize| {
        let out = container::run_engine(
            None,
            server.kind,
            &[
                "ps",
                "-q",
                "--filter",
                &format!("label=com.docker.compose.project={project}"),
            ],
        )
        .unwrap();
        assert_eq!(out.lines().count(), want);
    };
    running(2);
    // every service stops, and starts again
    container::stop(&server).unwrap();
    running(0);
    let (again, _, _) = p.up_ok(false);
    assert_eq!(again, server);
    running(2);
    let (again, _, _) = p.up_ok(true);
    assert_eq!(again, server);
    let kind = server.kind;
    container::run_engine(
        None,
        kind,
        &["compose", "-p", &project, "down", "-v", "-t", "0"],
    )
    .unwrap();
    let _ = container::run_engine(None, kind, &["volume", "rm", "nex-test-compose"]);
}

/// Features of a registry, one that another depends on or follows.
#[test]
fn features_of_a_registry() {
    if !wanted() {
        return;
    }
    let cache = std::env::temp_dir().join(format!("nex-devc-oci-{}", std::process::id()));
    let features = json!({
        "ghcr.io/devcontainers/features/node:1": {"version": "22"},
        "ghcr.io/devcontainers/features/common-utils:2": {},
    });
    let list = super::features::resolve(
        features.as_object().unwrap(),
        &[],
        &|dir| Ok(PathBuf::from(dir)),
        &cache,
        &|_| {},
    )
    .unwrap();
    let ids: Vec<&str> = list
        .iter()
        .filter_map(|f| f.manifest["id"].as_str())
        .collect();
    assert_eq!(ids, ["common-utils", "node"]);
    let missing = json!({"ghcr.io/devcontainers/features/no-such-thing:1": {}});
    let e = super::features::resolve(
        missing.as_object().unwrap(),
        &[],
        &|dir| Ok(PathBuf::from(dir)),
        &cache,
        &|_| {},
    )
    .unwrap_err();
    assert!(e.contains("no-such-thing"), "{e}");
    let _ = std::fs::remove_dir_all(&cache);
}
