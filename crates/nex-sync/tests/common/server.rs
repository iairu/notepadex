//! The Dropbox app folder in memory, served over HTTP.

use super::{Cloud, Device};
use nex_sync::{HttpRequest, Platform};
use std::future::Future;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::task::{Context, Poll, Waker};

/// Runs what never has to wait for something else.
pub fn now<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(out) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return out;
        }
    }
}

/// Milliseconds that every request takes.
pub static SLOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Answers the requests of a listener for good. The code to link with is
/// `CODE`; the access token `access0` is valid from the start.
pub fn serve(listener: TcpListener, log: bool) {
    let cloud = Cloud::new();
    cloud.borrow_mut().access_tokens.push("access0".into());
    let device = Device::new(&cloud, 1);
    for stream in listener.incoming().flatten() {
        // (A client that hung up is no reason to stop.)
        if let Err(e) = answer(stream, &device, log) {
            eprintln!("{e}");
        }
    }
}

fn answer(mut stream: TcpStream, device: &Device, log: bool) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(_method), Some(path)) = (parts.next(), parts.next()) else {
        return Ok(());
    };
    let host = if path.ends_with("/longpoll") {
        "https://notify.dropboxapi.com"
    } else if path.ends_with("/upload") || path.ends_with("/download") {
        "https://content.dropboxapi.com"
    } else {
        "https://api.dropboxapi.com"
    };
    let url = format!("{host}{path}");
    let mut headers = Vec::new();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let Some((name, value)) = header.trim_end().split_once(':') else {
            break;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap_or(0);
        }
        headers.push((name.to_owned(), value.trim().to_owned()));
    }
    let slow = SLOW.load(std::sync::atomic::Ordering::Relaxed);
    std::thread::sleep(std::time::Duration::from_millis(slow));
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    device.cloud.borrow_mut().now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let response = now(device.http(HttpRequest {
        method: "POST",
        url: url.clone(),
        headers,
        body,
    }))
    .expect("the fake cloud is online");
    if log {
        let paths = device.cloud.borrow().paths();
        eprintln!("{} {url} [{paths:?}]", response.status);
    }
    let mut head = format!("HTTP/1.1 {} X\r\n", response.status);
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        response.body.len()
    ));
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)
}
