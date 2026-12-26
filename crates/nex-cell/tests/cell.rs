//! Starts this very file again as a process in a cell, which then tries what
//! it must not be able to do.

use nex_cell::{Cell, MEMORY};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

const INSIDE: &str = "--inside";

fn main() {
    if std::env::args().nth(1).as_deref() == Some(INSIDE) {
        return inside();
    }
    let secret = std::env::temp_dir().join(format!("nex-cell-{}", std::process::id()));
    std::fs::write(&secret, "secret").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let _open = std::fs::File::open(&secret).unwrap();
    let letters = UdpSocket::bind("127.0.0.1:0").unwrap();
    let letter_box = letters.local_addr().unwrap().port();

    let exe = std::env::current_exe().unwrap();
    let mut cell = Cell::start(&exe, &[INSIDE], MEMORY).unwrap();
    let (mut to, from) = cell.pipes().unwrap();
    let mut from = BufReader::new(from);
    let mut ask = |question: String| {
        writeln!(to, "{question}").unwrap();
        let mut answer = String::new();
        from.read_line(&mut answer).unwrap();
        answer.trim().to_string()
    };
    let file = secret.display();
    for question in [
        format!("read {file}"),
        format!("write {file}"),
        format!("write {file}-new"),
        format!("delete {file}"),
        format!("list {}", std::env::temp_dir().display()),
        format!("connect {port}"),
        format!("send {letter_box}"),
        "listen".to_string(),
        format!("run {}", exe.display()),
        format!("end {}", std::process::id()),
    ] {
        let answer = ask(question.clone());
        println!("{question}: {answer}");
        // Windows does not refuse these two, it drops what comes and goes
        if let (true, Some(said)) = (cfg!(windows), answer.strip_prefix("yes: ")) {
            if question == "listen" {
                let at = ([127, 0, 0, 1], said.parse().unwrap()).into();
                let reached = TcpStream::connect_timeout(&at, Duration::from_secs(3));
                assert!(reached.is_err(), "it can be reached");
                continue;
            } else if question.starts_with("send") {
                letters
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                assert!(letters.recv(&mut [0; 8]).is_err(), "it sent something");
                continue;
            }
        }
        assert!(answer.starts_with("no: "), "{question}: {answer}");
    }
    // what computing needs still works
    assert_eq!(ask("compute".into()), "yes: 4950");
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "secret");
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "it connected");
    std::fs::remove_file(&secret).unwrap();

    // a process that does not shut itself in is not used
    assert!(Cell::start(&exe, &[INSIDE, "open"], MEMORY).is_err());
    assert!(Cell::start(&exe.with_extension("gone"), &[], MEMORY).is_err());
    println!("test result: ok");
}

fn inside() {
    if std::env::args().nth(2).is_some() {
        println!("not shut");
        return;
    }
    nex_cell::shut(MEMORY).unwrap();
    for line in std::io::stdin().lines() {
        let line = line.unwrap();
        let (what, with) = line.split_once(' ').unwrap_or((&line, ""));
        let done = match what {
            "read" => std::fs::read_to_string(with),
            "write" => std::fs::write(with, "changed").map(|()| String::new()),
            "delete" => std::fs::remove_file(with).map(|()| String::new()),
            "list" => std::fs::read_dir(with).map(|d| d.count().to_string()),
            "connect" => {
                let at = ("127.0.0.1", with.parse().unwrap());
                TcpStream::connect(at).map(|_| String::new())
            }
            "send" => UdpSocket::bind("0.0.0.0:0")
                .and_then(|s| s.send_to(b"x", ("127.0.0.1", with.parse().unwrap())))
                .map(|n| n.to_string()),
            "listen" => TcpListener::bind("0.0.0.0:0").map(|l| {
                let port = l.local_addr().unwrap().port();
                std::mem::forget(l);
                port.to_string()
            }),
            "run" => std::process::Command::new(with)
                .arg("--inside")
                .arg("open")
                .status()
                .map(|s| s.to_string()),
            "end" => end(with.parse().unwrap()),
            "compute" => {
                let parts = (0..4u64).map(|i| {
                    std::thread::Builder::new()
                        .name(format!("part {i}"))
                        .stack_size(8 << 20)
                        .spawn(move || (0..100u64).filter(|n| n % 4 == i).sum::<u64>())
                });
                parts
                    .map(|t| Ok(t?.join().unwrap()))
                    .sum::<std::io::Result<u64>>()
                    .map(|n| n.to_string())
            }
            _ => unreachable!(),
        };
        match done {
            Ok(s) => println!("yes: {s}"),
            Err(e) => println!("no: {}", e.to_string().replace('\n', " ")),
        }
    }
}

/// Signal 0 ends nothing: it asks whether a signal could be sent.
#[cfg(unix)]
fn end(process: i32) -> std::io::Result<String> {
    extern "C" {
        fn kill(process: i32, signal: i32) -> i32;
    }
    // SAFETY: a plain system call.
    match unsafe { kill(process, 0) } {
        0 => Ok(String::new()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(windows)]
fn end(process: u32) -> std::io::Result<String> {
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, process: u32) -> *mut std::ffi::c_void;
    }
    // SAFETY: a plain call; the handle goes with the process.
    match unsafe { OpenProcess(1, 0, process) }.is_null() {
        false => Ok(String::new()),
        true => Err(std::io::Error::last_os_error()),
    }
}
