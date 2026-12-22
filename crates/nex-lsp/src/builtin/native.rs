//! The engine on a thread of its own, behind pipes.

use super::{Engine, Keywords};
use crate::rpc::{read_message, write_message};
use serde_json::Value;
use std::io::{self, BufReader, Read, Write};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// How long typing has to pause before problems are looked for.
const PAUSE: Duration = Duration::from_millis(200);

/// One direction of the connection to the engine.
struct PipeWriter(Sender<Vec<u8>>);

struct PipeReader {
    rx: Receiver<Vec<u8>>,
    rest: Vec<u8>,
    at: usize,
}

fn pipe() -> (PipeReader, PipeWriter) {
    let (tx, rx) = channel();
    let reader = PipeReader {
        rx,
        rest: Vec::new(),
        at: 0,
    };
    (reader, PipeWriter(tx))
}

impl Write for PipeWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0
            .send(b.to_vec())
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(b.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.rest.len() {
            match self.rx.recv() {
                Ok(b) => (self.rest, self.at) = (b, 0),
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.rest.len() - self.at);
        out[..n].copy_from_slice(&self.rest[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

type Pipes = (Box<dyn Read + Send>, Box<dyn Write + Send>);

/// Starts the engine; the pipes are its output and its input.
pub fn start(keywords: Option<Keywords>) -> io::Result<Pipes> {
    let (from_client, to_engine) = pipe();
    let (from_engine, to_client) = pipe();
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("built-in-read".into())
        .spawn(move || {
            let mut r = BufReader::new(from_client);
            while let Ok(Some(m)) = read_message(&mut r) {
                if tx.send(m).is_err() {
                    return;
                }
            }
        })?;
    std::thread::Builder::new()
        .name("built-in".into())
        // deep recursion is not expected, long regex matches are
        .stack_size(8 << 20)
        .spawn(move || {
            let mut to_client = to_client;
            let out = Box::new(move |v: &Value| {
                let _ = write_message(&mut to_client, v);
            });
            run(Engine::new(out, keywords), rx)
        })?;
    Ok((Box::new(from_engine), Box::new(to_engine)))
}

fn run(mut engine: Engine, rx: Receiver<Value>) {
    loop {
        let m = if engine.dirty.is_empty() {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(PAUSE)
        };
        match m {
            Ok(m) => {
                if m["method"] == "exit" {
                    return;
                }
                engine.message(m);
            }
            Err(RecvTimeoutError::Timeout) => {
                engine.publish_changed();
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
