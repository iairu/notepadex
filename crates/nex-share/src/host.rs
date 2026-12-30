//! The process itself: it listens, and hands each connection to the service
//! it asks for, on a thread of its own.

use crate::{get, lock_file, meet, put, record, Record, ARGUMENT, GREETING, LINGER};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long it waits for the window that started it.
const FIRST: Duration = Duration::from_secs(20);
/// What it says on its standard output when it listens.
pub(crate) const READY: &str = "nex-share-ready";

/// What it is started with, on its standard input.
#[derive(Serialize, Deserialize)]
pub(crate) struct Order {
    pub dir: PathBuf,
    pub version: String,
}

/// A connection asked for this, with what it said. It answers with
/// [`put`]`(null)`, or with a text that says why not, and returns when the
/// connection is over and everything done for it has ended.
pub type Service = fn(TcpStream, Value);

/// Runs as the shared process when this one was started as that; the exit
/// code.
pub fn run_if_asked(services: &'static [(&'static str, Service)]) -> Option<i32> {
    if std::env::args_os().nth(1)? != ARGUMENT {
        return None;
    }
    Some(serve(services))
}

/// Reads the order from the standard input and runs until nobody needs it.
pub fn serve(services: &'static [(&'static str, Service)]) -> i32 {
    let mut text = String::new();
    let order = std::io::stdin()
        .read_to_string(&mut text)
        .ok()
        .and_then(|_| serde_json::from_str::<Order>(&text).ok());
    let Some(order) = order else { return 2 };
    match run(&order, services) {
        Ok(()) => 0,
        // (another one is there already)
        Err(_) => 1,
    }
}

fn private() -> std::fs::OpenOptions {
    let mut o = File::options();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

struct Count {
    connected: usize,
    /// When it ends, while nobody is connected.
    until: Instant,
}

type Counted = Arc<(Mutex<Count>, Condvar)>;

/// Somebody is connected as long as this lives, also when a service panics.
struct One(Counted);

impl One {
    fn new(count: &Counted) -> One {
        lock(count).connected += 1;
        One(count.clone())
    }
}

impl Drop for One {
    fn drop(&mut self) {
        let mut c = lock(&self.0);
        c.connected -= 1;
        c.until = Instant::now() + LINGER;
        self.0 .1.notify_all();
    }
}

fn lock(count: &Counted) -> std::sync::MutexGuard<'_, Count> {
    count.0.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run(order: &Order, services: &'static [(&'static str, Service)]) -> io::Result<()> {
    let held = private().open(lock_file(&order.dir, &order.version))?;
    // (`runs` in a window holds it for an instant)
    let mut tries = 0;
    while let Err(e) = held.try_lock() {
        tries += 1;
        if tries > 10 {
            return Err(e.into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    tidy(&order.dir);
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let secret = meet::hex(&meet::random()?);
    let file = record(&order.dir, &order.version);
    let part = file.with_extension("part");
    let found = serde_json::to_vec(&Record {
        port: listener.local_addr()?.port(),
        secret: secret.clone(),
    })?;
    // (removed first: only a new file is sure to be for the user alone)
    let _ = std::fs::remove_file(&part);
    private().open(&part)?.write_all(&found)?;
    std::fs::rename(&part, &file)?;

    let count: Counted = Arc::new((
        Mutex::new(Count {
            connected: 0,
            until: Instant::now() + FIRST,
        }),
        Condvar::new(),
    ));
    let counted = count.clone();
    std::thread::spawn(move || loop {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let (secret, count) = (secret.clone(), counted.clone());
        // (out of threads: this connection is dropped)
        let _ =
            std::thread::Builder::new().spawn(move || meet_one(stream, &secret, &count, services));
    });
    {
        // (println! ends the program when nobody reads)
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "\n{READY}").and_then(|_| out.flush());
    }
    let mut c = lock(&count);
    loop {
        let left = c.until.saturating_duration_since(Instant::now());
        if c.connected > 0 {
            c = (count.1.wait(c)).unwrap_or_else(PoisonError::into_inner);
        } else if left.is_zero() {
            break;
        } else {
            c = (count.1.wait_timeout(c, left))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
    // Still counting: who connects now is not let in any more, and finds the
    // next process. (The lock goes last.)
    let _ = std::fs::remove_file(&file);
    drop(held);
    std::mem::forget(c);
    Ok(())
}

/// Removes what processes of earlier versions left.
fn tidy(dir: &std::path::Path) {
    const OLD: Duration = Duration::from_secs(24 * 3600);
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = f.path();
        let old = (f.metadata().and_then(|m| m.modified()))
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > OLD));
        let version = path.file_stem().unwrap_or_default().to_string_lossy();
        if old && !crate::runs(dir, &version) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn meet_one(
    mut stream: TcpStream,
    secret: &str,
    count: &Counted,
    services: &[(&'static str, Service)],
) {
    if meet::answer(&mut stream, GREETING, secret).is_err() {
        return;
    }
    let _one = One::new(count);
    let Ok(mut greeting) = get(&mut stream) else {
        return;
    };
    let asked = greeting["service"].as_str().unwrap_or_default();
    match services.iter().find(|(name, _)| *name == asked) {
        Some((_, service)) => service(stream, greeting["hello"].take()),
        None => {
            let _ = put(&mut stream, &"no such service");
        }
    }
}
