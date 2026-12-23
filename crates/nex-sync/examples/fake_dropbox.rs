//! A Dropbox app folder in memory, served over HTTP on 127.0.0.1, to try
//! the applications against without an account:
//!
//! ```text
//! cargo run -p nex-sync --example fake_dropbox -- 48999
//! NOTEPADEX_DROPBOX_TEST_SERVER=http://127.0.0.1:48999 NOTEPADEX_DROPBOX_APP_KEY=app-key notepadex
//! ```
//!
//! (Debug builds of the desktop host only.) The code to link with is
//! `CODE`; the access token `access0` is valid from the start.

#[path = "../tests/common/mod.rs"]
mod common;

use common::{Cloud, Device};
use nex_sync::{HttpRequest, Platform};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn main() -> std::io::Result<()> {
    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(48999);
    let cloud = Cloud::new();
    cloud.borrow_mut().access_tokens.push("access0".into());
    let device = Device::new(&cloud, 1);
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("fake Dropbox on http://127.0.0.1:{port}");
    for stream in listener.incoming() {
        let mut stream = stream?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let mut parts = line.split_whitespace();
        let (Some(_method), Some(path)) = (parts.next(), parts.next()) else {
            continue;
        };
        let host = if path.ends_with("/longpoll") {
            "https://notify.dropboxapi.com"
        } else if path.starts_with("/oauth2/") || path.starts_with("/2/auth/") {
            "https://api.dropboxapi.com"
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
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        cloud.borrow_mut().now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let response = pollster::block_on(device.http(HttpRequest {
            method: "POST",
            url: url.clone(),
            headers,
            body,
        }))
        .expect("the fake cloud is online");
        eprintln!("{} {url} [{:?}]", response.status, cloud.borrow().paths());
        let mut head = format!("HTTP/1.1 {} X\r\n", response.status);
        for (name, value) in &response.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n\r\n",
            response.body.len()
        ));
        stream.write_all(head.as_bytes())?;
        stream.write_all(&response.body)?;
    }
    Ok(())
}
