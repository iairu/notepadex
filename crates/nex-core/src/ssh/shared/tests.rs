//! The script is run by the shells of this computer, without `ssh`; the
//! whole with a local sshd (`NOTEPADEX_SFTP_TEST=user@host:port`).

use super::*;

#[test]
fn reads_news() {
    let news = read_news(b"d/w/src\nf/w/src/a b.rs\nf/w/c.rs\nd/\nf/top\nb.rs\n");
    assert_eq!(
        news,
        [
            News::Folder("/w/src".into()),
            News::File("/w/src/a b.rs".into(), true),
            News::File("/w/c.rs".into(), false),
            News::Folder("/".into()),
            News::File("/top".into(), true),
        ]
    );
    let many = "f/x\n".repeat(MOST_NEWS);
    assert_eq!(read_news(many.as_bytes()), [News::Everything]);
}

/// The script in `shell`, connected as `ssh` would be.
#[cfg(unix)]
fn helper(shell: &[&str]) -> Option<Arc<Connection>> {
    // ends with its input, not when it is killed: neither does a server's
    let there = std::process::Command::new("which").arg(shell[0]).output();
    if !there.is_ok_and(|o| o.status.success()) {
        return None;
    }
    // With BusyBox, all its programs are its own, as on Alpine Linux. (Some
    // systems build it to take those of the PATH.)
    let mut path = std::env::var_os("PATH").unwrap_or_default();
    if shell[0] == "busybox" {
        static ITS_OWN: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        let programs = ITS_OWN.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("nex-busybox-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut install = std::process::Command::new("busybox");
            install.args(["--install", "-s"]).arg(&dir);
            assert!(install.status().unwrap().success());
            dir
        });
        let all = std::iter::once(programs.clone()).chain(std::env::split_paths(&path));
        path = std::env::join_paths(all).unwrap();
    }
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat | \"$@\"", "sh"])
        .args(shell)
        .args(["-c", HELPER])
        .env("SHELL", "/bin/sh")
        .env("PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let stdin = child.stdin.take()?;
    let mut stdout = BufReader::new(child.stdout.take()?);
    assert!(ready(&mut stdout), "{shell:?}");
    listen(child, stdin, stdout, "test")
}

#[cfg(unix)]
fn shells() -> Vec<Arc<Connection>> {
    let all: [&[&str]; 5] = [
        &["/bin/sh"],
        &["dash"],
        &["bash"],
        &["busybox", "sh"],
        &["zsh"],
    ];
    let found: Vec<_> = all.iter().filter_map(|s| helper(s)).collect();
    assert!(!found.is_empty());
    found
}

#[cfg(unix)]
#[test]
fn runs_commands_side_by_side() {
    for c in shells() {
        let out = c
            .run("cat; echo \"it's\"\necho e >&2; exit 3", b"in\n")
            .unwrap();
        assert!(!out.ok);
        assert_eq!(
            (&out.stdout[..], &out.stderr[..]),
            (&b"in\nit's\n"[..], &b"e\n"[..])
        );
        // no input is no input, not that of the script
        assert!(c.run("cat", b"").unwrap().stdout.is_empty());
        // bytes that are no text, and more of them than a pipe holds
        let big: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        std::thread::scope(|s| {
            let slow = s.spawn(|| {
                let out = c.run("sleep 1; echo slow", b"").unwrap();
                (out.stdout, Instant::now())
            });
            let quick: Vec<_> = (0..30)
                .map(|_| s.spawn(|| c.run("cat", &big).unwrap().stdout == big))
                .collect();
            assert!(c.run("echo quick", b"").unwrap().stdout == b"quick\n");
            let quick_at = Instant::now();
            assert!(quick.into_iter().all(|q| q.join().unwrap()));
            let (slow, slow_at) = slow.join().unwrap();
            assert_eq!(slow, b"slow\n");
            assert!(quick_at < slow_at);
        });
        let (tx, rx) = channel();
        c.send(Waiting::Pong(tx), |id| format!("ping {id}\n").into_bytes());
        rx.recv_timeout(PATIENCE).unwrap();
        c.end();
        assert!(!c.responds());
        assert!(c.run("true", b"").is_none());
    }
}

/// The folder of the script goes with the connection, and a command whose
/// input did not come whole is not run.
#[cfg(unix)]
#[test]
fn leaves_nothing_behind() {
    let c = helper(&["/bin/sh"]).unwrap();
    // its descriptor 3 is closed for the commands
    assert!(!c.run("true >&3", b"").unwrap().ok);
    c.end();
    let mark = std::env::temp_dir().join(format!("nex-half-{}", std::process::id()));
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", HELPER])
        .env("TMPDIR", {
            std::fs::create_dir_all(&mark).unwrap();
            &mark
        })
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let command = format!("touch {}/ran", mark.display());
    stdin
        .write_all(format!("run 1 1 100\n{command}\nhalf").as_bytes())
        .unwrap();
    drop(stdin);
    child.wait().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::read_dir(&mark).unwrap().count(), 0);
    std::fs::remove_dir_all(&mark).unwrap();
}

#[cfg(unix)]
#[test]
fn finds_changed_files() {
    let dir = std::env::temp_dir().join(format!("nex-news-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["my src", ".git/objects", "node_modules"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("old.txt"), "1").unwrap();
    // (BusyBox also names what changed in the second before)
    std::thread::sleep(Duration::from_secs(2));
    for c in shells() {
        let (tx, rx) = channel();
        let list = format!("{}\n", dir.display());
        let id = c
            .send(Waiting::News(tx), |id| {
                format!("watch {id} 1\n{list}").into_bytes()
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(700));
        std::fs::write(dir.join("my src/new.rs"), "x").unwrap();
        std::fs::write(dir.join("old.txt"), "2").unwrap();
        std::fs::write(dir.join(".git/objects/x"), "").unwrap();
        std::fs::write(dir.join("node_modules/x"), "").unwrap();
        let at = |p: &str| dir.join(p).to_string_lossy().into_owned();
        let news = read_news(&rx.recv_timeout(Duration::from_secs(15)).unwrap());
        assert!(news.contains(&News::Folder(at("my src"))), "{news:?}");
        assert!(news.contains(&News::File(at("my src/new.rs"), true)));
        assert!(news.contains(&News::File(at("old.txt"), false)));
        assert_eq!(news.len(), 3, "{news:?}");
        std::fs::remove_file(dir.join("my src/new.rs")).unwrap();
        let news = read_news(&rx.recv_timeout(Duration::from_secs(15)).unwrap());
        assert_eq!(news, [News::Folder(at("my src"))]);
        // nothing changed: nothing is said
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_err());
        let _ = c.write(format!("unwatch {id}\n").as_bytes());
        c.end();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Over `ssh`: one connection for many commands, a new one when it broke,
/// and what that means for a command that was under way.
#[cfg(unix)]
#[test]
fn over_ssh() {
    let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
        return;
    };
    let server = Server::parse(&target).unwrap();
    let read = |c: &str| {
        crate::ssh::read(&server, c, None).map(|o| String::from_utf8(o).unwrap().trim().to_string())
    };
    // the port of this side tells the connections apart
    let port = || read("echo $SSH_CLIENT | cut -d' ' -f2").unwrap();
    let first = port();
    assert_eq!(port(), first);
    assert_eq!(crate::ssh::run(&server, "echo a; exit 1"), Err("a".into()));
    assert_eq!(
        crate::ssh::run(&server, "echo no >&2; exit 1"),
        Err("no".into())
    );

    let dir = read("mktemp -d").unwrap();
    let (tx, rx) = channel();
    let watch = watch(&server, vec![dir.clone()], move |news| {
        let _ = tx.send(news);
    });
    while !watch.live() {
        std::thread::sleep(Duration::from_millis(20));
    }
    let broken = || {
        let Made::Up(c) = connection(&server) else {
            panic!("no connection")
        };
        let c = c.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            c.end();
        });
    };
    // one that writes is not run twice
    broken();
    let e = crate::ssh::run(&server, &format!("echo x >> {dir}/n; sleep 2")).unwrap_err();
    assert!(
        e.contains("lost") && e.contains("may have been done"),
        "{e}"
    );
    assert_eq!(read(&format!("cat {dir}/n")).unwrap(), "x");
    let second = port();
    assert_ne!(first, second);
    // one that reads is
    broken();
    assert_eq!(read("sleep 2; echo read").unwrap(), "read");
    // the watch comes back by itself, and says that it was away
    let all = [News::Everything];
    while rx.recv_timeout(Duration::from_secs(30)).unwrap() != all {}
    drop(watch);
    crate::ssh::run(&server, &format!("rm -rf {dir}")).unwrap();
}

/// How long commands take, each over its own connection and over the shared
/// one: `cargo test -p nex-core --release -- --ignored --nocapture speed`.
#[test]
#[ignore = "a measurement"]
fn speed() {
    let target = std::env::var("NOTEPADEX_SFTP_TEST").expect("NOTEPADEX_SFTP_TEST=user@host:port");
    let command = std::env::var("NOTEPADEX_SFTP_COMMAND").unwrap_or_else(|_| "true".into());
    let server = Server::parse(&target).unwrap();
    let median = |f: &dyn Fn()| {
        let mut times: Vec<f64> = (0..21)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        times[10]
    };
    let own = median(&|| drop(crate::ssh::run_bytes(&server, &command, None).unwrap()));
    crate::ssh::run(&server, "true").unwrap();
    let shared = median(&|| drop(crate::ssh::run(&server, &command).unwrap()));
    println!("{target} `{command}`: own {own:.0} ms, shared {shared:.0} ms");
}
