//! A connection at work: a thread that reads and one that writes.

use crate::secure::Halves;
use crate::wire;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// A quiet connection still says this often that it is there...
const PING: Duration = Duration::from_secs(5);
/// ...and one that says nothing for this long is gone.
pub const SILENCE: Duration = Duration::from_secs(20);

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
    receiver.set_silence(SILENCE)?;
    sender.set_silence(SILENCE)?;
    let (tx, rx) = mpsc::channel::<Out>();
    let over = Arc::new(AtomicBool::new(false));
    let ended = over.clone();
    std::thread::Builder::new()
        .name("collab-write".into())
        .spawn(move || {
            let whole = loop {
                let message = match rx.recv_timeout(PING) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => ping(),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break true,
                };
                if sender.send(&wire::encode(&message)).is_err() {
                    break false;
                }
            };
            ended.store(true, Ordering::Relaxed);
            if whole {
                sender.finish();
            } else {
                sender.close();
            }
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
            receiver.close();
            deliver(None);
        })?;
    Ok(tx)
}
