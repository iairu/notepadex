//! A shell that others type in (nex_fence::Guest), and what they may try.
#![cfg(target_os = "linux")]

use nex_fence::{Guest, Limits, Sites};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Place {
    home: PathBuf,
    shared: PathBuf,
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// A home folder with a repository in it, one folder of which is shared.
fn place() -> Option<Place> {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let home = base.join(format!("guest-{}", std::process::id()));
    let shared = home.join("work/shared");
    for d in [
        "work/.git",
        "work/shared",
        ".cache/uv",
        ".cargo/bin",
        ".cargo/registry",
        "dotfiles/bin",
        "dotfiles/.git",
    ] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    for f in [
        "letter.txt",
        "work/plan.txt",
        "work/.git/config",
        ".gitconfig",
        ".cargo/config.toml",
        ".cargo/registry/x",
        ".cache/uv/x",
        "dotfiles/bin/tool",
        "dotfiles/keys",
        "work/shared/ours.txt",
    ] {
        std::fs::write(home.join(f), "eyes only").unwrap();
    }
    let path = std::env::var("PATH").unwrap();
    let path = format!("{path}:{}", home.join("dotfiles/bin").display());
    // SAFETY: the only test of this program, before it starts anything.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("PATH", path);
        std::env::set_var("SOME_TOKEN", "eyes only");
        std::env::set_var("DATABASE", "postgres://me:eyes@localhost/x");
        for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            std::env::remove_var(v);
            std::env::remove_var(v.to_lowercase());
        }
    }
    let p = Place { home, shared };
    nex_fence::configure(nex_fence::Setup {
        data: p.home.join("fence"),
        read: Vec::new(),
        log: None,
    });
    if let Err(e) = nex_fence::guest_support() {
        println!("not tried: {e}");
        return None;
    }
    Some(p)
}

fn limits(p: &Place, sites: Option<&[&str]>) -> Limits {
    Limits {
        projects: vec![p.shared.clone()],
        sites: sites.map(|list| Sites {
            id: "guest".into(),
            name: "Shared terminal".into(),
            list: list.iter().map(|s| s.to_string()).collect(),
        }),
        guest: Some(Guest {
            id: "guest".into(),
            tty: None,
        }),
        ..Default::default()
    }
}

fn run(l: &Limits, dir: &Path, program: &str, args: &[&str]) -> String {
    let mut c = l.command(Path::new(program)).unwrap();
    let c = c.args(args).current_dir(dir).stdin(Stdio::null());
    let o = c.output().unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

const REACH: &str = r#"
import socket, sys
port, file = int(sys.argv[1]), sys.argv[2]
def tries(name, f):
    try: f(); print(name, "yes", flush=True)
    except OSError as e: print(name, "no", flush=True)
def to(family, at):
    s = socket.socket(family); s.settimeout(3); s.connect(at)
tries("here", lambda: to(socket.AF_INET, ("127.0.0.1", port)))
tries("file", lambda: to(socket.AF_UNIX, file))
tries("abstract", lambda: to(socket.AF_UNIX, "\0" + file))
def pair():
    a, b = socket.socketpair(); a.send(b"x"); b.recv(1)
tries("pair", pair)
def itself():
    l = socket.create_server(("127.0.0.1", 0)); to(socket.AF_INET, l.getsockname())
tries("itself", itself)
"#;

#[test]
fn guests_reach_the_shared_folder_only() {
    let Some(p) = place() else { return };
    let temp = std::env::temp_dir().join(format!("nex-guest-{}", std::process::id()));
    std::fs::write(&temp, "eyes only").unwrap();
    let sites = nex_fence::guest_sites_support();
    println!("sites: {sites:?}");
    let ways: &[Option<&[&str]>] = if sites.is_ok() {
        &[None, Some(&[])]
    } else {
        &[None]
    };
    for way in ways {
        let l = limits(&p, *way);
        let sh = |script: &str| run(&l, &p.shared, "/bin/sh", &["-c", script]);
        let h = p.home.display();
        for f in [
            "letter.txt",
            "work/plan.txt",
            "work/.git/config",
            ".gitconfig",
            ".cargo/config.toml",
            ".cargo/registry/x",
            ".cache/uv/x",
            "dotfiles/keys",
        ] {
            let said = sh(&format!("cat '{h}/{f}'"));
            assert!(!said.contains("eyes") && !said.is_empty(), "{f}: {said}");
        }
        let said = sh(&format!("cat '{}'; env", temp.display()));
        assert!(!said.contains("eyes"), "{said}");
        // what is on the PATH runs
        assert!(sh(&format!("cat '{h}/dotfiles/bin/tool'")).contains("eyes"));
        let said = sh("cat ours.txt && echo new > made.txt && echo done");
        assert!(said.contains("eyes") && said.contains("done"), "{said}");
        // nothing is written elsewhere, a link out of the folder included
        let said = sh(&format!(
            "echo x > '{h}/.cargo/bin/x'; echo x > '{h}/.bashrc'; ln -s '{h}/letter.txt' out; cat out"
        ));
        assert!(!said.contains("eyes"), "{said}");
        assert!(!p.home.join(".cargo/bin/x").exists() && !p.home.join(".bashrc").exists());
        std::fs::remove_file(p.shared.join("out")).unwrap();
        // its own home folder and temporary files
        let said = sh("cd && echo mine > a && cat ~/a && f=$(mktemp) && echo $f && pwd");
        assert!(said.contains("mine"), "{said}");
        assert_eq!(said.matches("fence/shared/").count(), 2, "{said}");
        // other terminals, a camera...
        let said = sh("ls /dev/pts /dev/shm; echo x > /dev/null && echo fine; echo err >&2");
        assert_eq!(said.matches("denied").count(), 2, "{said}");
        assert!(said.contains("fine"), "{said}");

        if Command::new("python3").arg("-V").output().is_err() {
            continue;
        }
        let l1 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l1.local_addr().unwrap().port().to_string();
        let file = std::env::temp_dir().join(format!("nex-guest-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let _l2 = UnixListener::bind(&file).unwrap();
        let said = run(
            &l,
            &p.shared,
            "python3",
            &["-c", REACH, &port, file.to_str().unwrap()],
        );
        let here = if way.is_none() { "yes" } else { "no" };
        assert!(said.starts_with(&format!("here {here}\n")), "{said}");
        assert!(
            said.contains("file no\nabstract no\npair yes\nitself "),
            "{said}"
        );
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_file(temp).unwrap();

    // a program on this computer, once that is allowed
    let curl = Command::new("curl").arg("-V").output().is_ok();
    if sites.is_ok() && curl {
        let l1 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l1.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = l1.accept() {
                use std::io::{Read, Write};
                let _ = s.read(&mut [0; 1000]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello");
            }
        });
        let ask = format!("curl -s -m 10 http://localhost:{port}/");
        let site = format!("localhost:{port}");
        for (list, answer) in [(vec![], false), (vec![site.as_str()], true)] {
            let l = limits(&p, Some(&list));
            let said = run(&l, &p.shared, "/bin/sh", &["-c", &ask]);
            assert_eq!(said.contains("hello"), answer, "{list:?} {said}");
        }
    }

    // never the whole home folder
    let mut l = limits(&p, None);
    l.projects = vec![p.home.clone()];
    let why = l.command(Path::new("/bin/sh")).unwrap_err();
    assert!(why.contains("home folder"), "{why}");
}
