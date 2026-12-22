//! A connection at work: a thread that reads and one that writes.

use crate::secure::Halves;
use crate::wire;
use serde::{Deserialize, Serialize};
use std::net::Shutdown;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// A quiet connection still says this often that it is there...
const PING: Duration = Duration::from_secs(5);
/// ...and one that says nothing for this long is gone.
const SILENCE: Duration = Duration::from_secs(20);

/// Starts both threads. What is put into the returned channel is sent;
/// dropping it ends the connection once everything is out. `deliver` gets
/// the messages, and None when the connection has ended.
pub fn start<In, Out>(
    (mut receiver, mut sender): Halves,
    ping: fn() -> Out,
    deliver: impl Fn(Option<In>) + Send + 'static,
) -> std::io::Result<mpsc::Sender<Out>>
where
    In: for<'a> Deserialize<'a>,
    Out: Serialize + Send + 'static,
{
    receiver.stream().set_read_timeout(Some(SILENCE))?;
    sender.stream().set_write_timeout(Some(SILENCE))?;
    let (tx, rx) = mpsc::channel::<Out>();
    let over = Arc::new(AtomicBool::new(false));
    let ended = over.clone();
    std::thread::Builder::new()
        .name("collab-write".into())
        .spawn(move || {
            let how = loop {
                let message = match rx.recv_timeout(PING) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => ping(),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Shutdown::Write,
                };
                if sender.send(&wire::encode(&message)).is_err() {
                    break Shutdown::Both;
                }
            };
            ended.store(true, Ordering::Relaxed);
            let _ = sender.stream().shutdown(how);
        })?;
    std::thread::Builder::new()
        .name("collab-read".into())
        .spawn(move || {
            while let Ok(bytes) = receiver.receive() {
                let Some(message) = wire::decode(&bytes) else {
                    break;
                };
                deliver(Some(message));
                if over.load(Ordering::Relaxed) {
                    break;
                }
            }
            let _ = receiver.stream().shutdown(Shutdown::Both);
            deliver(None);
        })?;
    Ok(tx)
}
