//! Debug sessions on a server, with a stand-in for `ssh` that runs its
//! command here (`NOTEPADEX_SSH`), and for `wsl.exe` (`NOTEPADEX_WSL`).
#![cfg(target_os = "linux")]

use nex_core::ssh::{local_of, Server};
use nex_ext_host::dap::{AdapterStart, Command, Session, SessionStart, SourceBreakpoint, Update};
use nex_fence::Limits;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

fn program(dir: &Path, name: &str, text: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// The folder of the tests, with the stand-ins set up.
fn setup() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
        // the command is the last argument; sshd gives it a session
        let ssh = "#!/bin/sh\nfor a; do :; done\nexec setsid -w /bin/sh -c \"$a\"\n";
        let ssh = program(&dir, "ssh", ssh);
        // -d <distro> -e <program and arguments>
        let wsl = "#!/bin/sh\n[ \"$1 $3\" = '-d -e' ] || exit 9\nshift 3\nexec \"$@\"\n";
        let wsl = program(&dir, "wsl", wsl);
        std::fs::create_dir(dir.join("home")).unwrap();
        // the program of Restricted Mode, which `cargo test --workspace`
        // builds beside this one
        let exe = std::env::current_exe().unwrap();
        let mut fence = exe.ancestors().map(|p| p.join("nex-fence-there"));
        if let Some(fence) = fence.find(|p| p.is_file()) {
            for system in ["linux-x64", "linux-arm64"] {
                std::fs::copy(&fence, dir.join(system)).unwrap();
            }
        }
        // SAFETY: every test comes through here before it starts a thread
        // that reads the environment.
        unsafe {
            std::env::set_var("NOTEPADEX_FENCE", &dir);
            std::env::set_var("NOTEPADEX_SSH", ssh);
            std::env::set_var("NOTEPADEX_WSL", wsl);
            std::env::set_var("NOTEPADEX_SFTP_CACHE", dir.join("stand-ins"));
            std::env::set_var("XDG_CACHE_HOME", dir.join("cache"));
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", dir.join("home"));
        }
        dir
    })
}

fn start(server: &Server, port: Option<u16>, limits: Option<Limits>) -> (Session, PathBuf) {
    // the path has what a stand-in's name encodes
    let there = "/srv/a:b/prog.py";
    let file = local_of(server, there);
    let elsewhere = PathBuf::from("/somewhere/else.py");
    let args = port.map(|p| vec!["--listen".to_string(), p.to_string()]);
    let s = Session::start(
        SessionStart {
            adapter_id: "fake".into(),
            adapter: AdapterStart {
                program: Some(env!("CARGO_BIN_EXE_nex-fake-dap").into()),
                args: args.unwrap_or_default(),
                env: vec![("NEX_FAKE_DAP_CAPS".into(), "it's 1".into())],
                tcp: port.map(|p| ("127.0.0.1".into(), p, None)),
                server: Some(server.clone()),
                limits,
                ..Default::default()
            },
            request: "launch".into(),
            configuration: json!({"program": there}),
            breakpoints: [
                (file.clone(), vec![SourceBreakpoint::at(3)]),
                (elsewhere, vec![SourceBreakpoint::at(1)]),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        },
        || {},
    );
    (s, file)
}

fn stops_steps_and_ends(server: &Server, port: Option<u16>) {
    stops_within(server, port, None);
}

fn stops_within(server: &Server, port: Option<u16>, limits: Option<Limits>) {
    let (s, file) = start(server, port, limits);
    let mut said = String::new();
    let mut stops = Vec::new();
    loop {
        match s
            .updates
            .recv_timeout(Duration::from_secs(20))
            .expect(&said)
        {
            Update::Output(_, t) => said.push_str(&t),
            Update::Verified(p, _) => assert_eq!(p, file),
            Update::Stopped { frames, .. } => {
                assert_eq!(frames[0].path.as_deref(), Some(file.as_path()));
                stops.push(frames[0].line);
                s.send(if stops.len() == 1 {
                    Command::Next
                } else {
                    Command::Continue
                });
            }
            Update::Ended(e) => {
                assert_eq!(e, None, "{said}");
                break;
            }
            _ => {}
        }
    }
    assert_eq!(stops, [3, 4], "{said}");
    assert!(said.contains("running /srv/a:b/prog.py"), "{said}");
}

#[test]
fn over_the_standard_streams() {
    setup();
    stops_steps_and_ends(&Server::parse("me@host").unwrap(), None);
}

#[test]
fn over_a_port() {
    setup();
    let server = Server::parse("me@host").unwrap();
    let port = nex_core::there::free_port(&server).unwrap();
    stops_steps_and_ends(&server, Some(port));
}

#[test]
fn in_a_distro() {
    setup();
    let server = Server::wsl(&nex_core::wsl::Distro::new("Ubuntu"));
    assert!(nex_core::there::platform(&server).is_ok());
    stops_steps_and_ends(&server, None);
    let port = nex_core::there::free_port(&server).unwrap();
    stops_steps_and_ends(&server, Some(port));
}

/// In Restricted Mode, once its program is there.
#[cfg(target_os = "linux")]
#[test]
fn within_limits() {
    use nex_core::there::{run, sh};
    use nex_fence::there;
    let dir = setup();
    if !dir.join("linux-x64").is_file() {
        eprintln!("not tried: nex-fence-there is not built");
        return;
    }
    let adapter = Path::new(env!("CARGO_BIN_EXE_nex-fake-dap"));
    let distro = nex_core::wsl::Distro::new("Ubuntu");
    for server in [Server::parse("me@host").unwrap(), Server::wsl(&distro)] {
        let said = run(&server, &there::look()).unwrap();
        let system = said.lines().find_map(|l| l.strip_prefix("NEX:system="));
        let program = there::program(system.unwrap()).unwrap();
        let script = nex_core::ssh::login_shell(&server, &sh(&there::install()));
        nex_core::ssh::run_input(&server, &script, Some(program)).unwrap();
        let can = there::Support::parse(&run(&server, &there::check()).unwrap()).unwrap();
        if can.files.is_err() || can.sites.is_err() {
            eprintln!("not tried: {can:?}");
            return;
        }
        let limits = Limits {
            projects: vec![dir.join("project")],
            folders: vec![nex_fence::Folder {
                path: adapter.parent().unwrap().into(),
                write: false,
            }],
            sites: Some(nex_fence::Sites {
                id: "sftp://me@host/project".into(),
                name: "Code of project".into(),
                list: Vec::new(),
            }),
            server: Some(there::OnServer {
                must: true,
                not_at_home: false,
            }),
            ..Default::default()
        };
        stops_within(&server, None, Some(limits.clone()));
        let port = nex_core::there::free_port(&server).unwrap();
        stops_within(&server, Some(port), Some(limits));
    }
}

#[test]
fn an_adapter_that_does_not_start_says_why() {
    setup();
    let server = Server::parse("me@host").unwrap();
    for tcp in [None, Some(("127.0.0.1".to_string(), 1, None))] {
        let s = Session::start(
            SessionStart {
                adapter: AdapterStart {
                    program: Some("/no/such/adapter".into()),
                    tcp,
                    server: Some(server.clone()),
                    ..Default::default()
                },
                ..Default::default()
            },
            || {},
        );
        let why = loop {
            if let Update::Ended(e) = s.updates.recv_timeout(Duration::from_secs(20)).unwrap() {
                break e.unwrap();
            }
        };
        assert!(why.contains("/no/such/adapter"), "{why}");
    }
}

#[test]
fn an_adapter_is_copied_once() {
    let dir = setup();
    let server = Server::parse("me@host").unwrap();
    let here = dir.join("adapter");
    std::fs::create_dir_all(here.join("bin")).unwrap();
    program(&here.join("bin"), "run", "#!/bin/sh\necho ran\n");
    let told = std::cell::Cell::new(0);
    let push = || {
        nex_ext_host::there::push(&server, &here, "extensions/x", &|_| {
            told.set(told.get() + 1)
        })
        .unwrap()
    };
    let there = push();
    assert_eq!(
        there,
        format!("{}/cache/notepadex/extensions/x", dir.display())
    );
    let ran = nex_core::ssh::run(&server, &format!("{there}/bin/run")).unwrap();
    assert_eq!(ran, "ran\n");
    assert_eq!(push(), there);
    assert_eq!(told.get(), 1);
    std::fs::write(here.join("new.js"), "1").unwrap();
    push();
    assert_eq!(told.get(), 2);
    assert!(Path::new(&there).join("new.js").is_file());
}
