//! The process that reads, seen from both ends of its pipes.
//!
//! NotepadEX starts itself again with [`ARGUMENT`]. Each question and each
//! answer is a frame: three numbers (how long the message is, how long the
//! bytes after it are, and which question it is), the message (postcard),
//! the bytes. Several questions can be open at a time.

use super::{answer, Answer, Ask, Reply, Shelf};
use nex_cell::Cell;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

const ARGUMENT: &str = "--read-apart";

/// What a process is for. Its name is the argument after [`ARGUMENT`].
#[derive(Clone, Copy, PartialEq)]
pub(super) enum For {
    /// Pictures, or one PDF.
    Plain,
    /// Pictures with the system's fonts, for text in SVG.
    Fonts,
    /// One Word, EPUB, HTML or Excel file.
    Office,
}

impl For {
    const ALL: [For; 3] = [For::Plain, For::Fonts, For::Office];

    fn name(self) -> &'static str {
        match self {
            For::Plain => "plain",
            For::Fonts => "fonts",
            For::Office => "office",
        }
    }

    /// The most memory it may have.
    fn memory(self) -> u64 {
        match self {
            // three million cells take 1.2 GB, and a sheet can have a
            // million rows
            For::Office => 16 << 30,
            _ => nex_cell::MEMORY,
        }
    }
}

/// The longest a picture may take, and a PDF to be opened.
const LIMIT: Duration = Duration::from_secs(30);
/// How long the process for pictures stays for the next one.
const IDLE: Duration = Duration::from_secs(60);
/// The most pictures read at a time.
const TURNS: usize = 4;
/// How often the reader of one PDF may fail before no new one is started.
const FAULTS: u32 = 4;
/// Objects can lie deep in each other.
pub(super) const STACK: usize = 32 << 20;
/// The longest message and the most bytes that are taken from the process.
const MESSAGE: u32 = 256 << 20;
const BYTES: u64 = 2 << 30;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ----- frames ------------------------------------------------------------------

fn write_frame(to: &mut impl Write, id: u32, message: &[u8], bytes: &[u8]) -> io::Result<()> {
    let mut head = Vec::with_capacity(16 + message.len());
    head.extend((message.len() as u32).to_le_bytes());
    head.extend((bytes.len() as u64).to_le_bytes());
    head.extend(id.to_le_bytes());
    head.extend(message);
    to.write_all(&head)?;
    to.write_all(bytes)?;
    to.flush()
}

fn read_frame(from: &mut impl Read) -> io::Result<(u32, Vec<u8>, Vec<u8>)> {
    let mut head = [0; 16];
    from.read_exact(&mut head)?;
    let message = u32::from_le_bytes(head[..4].try_into().unwrap());
    let bytes = u64::from_le_bytes(head[4..12].try_into().unwrap());
    let id = u32::from_le_bytes(head[12..].try_into().unwrap());
    if message > MESSAGE || bytes > BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // (the memory is taken as the bytes come, not as they are announced)
    let mut take = |n: u64| {
        let mut out = Vec::new();
        match from.by_ref().take(n).read_to_end(&mut out)? as u64 {
            got if got == n => Ok(out),
            _ => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
        }
    };
    Ok((id, take(message.into())?, take(bytes)?))
}

// ----- the process that reads --------------------------------------------------

/// Shuts this process in and reads what it is given, when it was started for
/// that. First of all in `main`: nothing else may have begun.
pub fn run_if_asked() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != ARGUMENT {
        return None;
    }
    let what = args.next();
    let what = For::ALL
        .into_iter()
        .find(|w| what.as_ref().is_some_and(|a| a == w.name()));
    Some(what.map_or(1, serve))
}

pub(super) fn serve(what: For) -> i32 {
    if what == For::Fonts {
        crate::md_images::load_fonts();
    } else {
        super::picture::no_fonts();
    }
    if nex_cell::shut(what.memory()).is_err() {
        return 1;
    }
    let shelf = Arc::new(Shelf::default());
    let busy = Arc::new(AtomicUsize::new(0));
    let mut from = io::BufReader::new(io::stdin().lock());
    // ends with NotepadEX, whatever is still being read
    while let Ok((id, message, bytes)) = read_frame(&mut from) {
        let Ok(ask) = postcard::from_bytes::<Ask>(&message) else {
            return 1;
        };
        let (shelf, busy) = (shelf.clone(), busy.clone());
        busy.fetch_add(1, Ordering::Relaxed);
        let work = move || {
            #[cfg(test)]
            super::tests::end_if_asked(&bytes);
            let (answer, bytes) = answer(&shelf, ask, bytes);
            // (written in one piece: the lock is held)
            let mut out = io::stdout().lock();
            let written = postcard::to_stdvec(&answer)
                .map_err(io::Error::other)
                .and_then(|m| write_frame(&mut out, id, &m, &bytes));
            if written.is_err() {
                std::process::exit(1);
            }
            busy.fetch_sub(1, Ordering::Relaxed);
        };
        if std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(work)
            .is_err()
        {
            return 1;
        }
    }
    0
}

// ----- NotepadEX, which asks ---------------------------------------------------

/// The user wants files read without the process, as the system refuses it.
static HERE: AtomicBool = AtomicBool::new(false);
/// Why it was refused, and when.
static REFUSED: Mutex<Option<(Instant, String)>> = Mutex::new(None);

/// Whether files are read in the process. (The tests' program is not
/// NotepadEX: those that are about the process ask for it.)
pub fn apart() -> bool {
    #[cfg(test)]
    if !Apart::is_on() {
        return false;
    }
    !HERE.load(Ordering::Relaxed)
}

/// While a test holds this, its thread reads files in the process.
#[cfg(test)]
pub struct Apart(());

#[cfg(test)]
thread_local!(static APART: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
/// The same for all threads, see [`refuse_for_tests`].
#[cfg(test)]
static ALL_APART: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
impl Apart {
    pub fn on() -> Apart {
        APART.set(true);
        Apart(())
    }

    fn is_on() -> bool {
        APART.get() || ALL_APART.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
impl Drop for Apart {
    fn drop(&mut self) {
        APART.set(false);
    }
}

/// Goes on as on a system that refuses the process. Only for a test with a
/// program of its own.
#[cfg(test)]
pub fn refuse_for_tests() {
    ALL_APART.store(true, Ordering::Relaxed);
    *lock(&REFUSED) = Some((
        Instant::now(),
        "NotepadEX reads it only in a protected process, and it was refused".into(),
    ));
}

pub fn refused() -> bool {
    apart() && lock(&REFUSED).is_some()
}

/// Reads files in NotepadEX itself from now on, until it is closed.
pub fn without_protection() {
    HERE.store(true, Ordering::Relaxed);
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fault {
    /// The process ended.
    Gone,
    /// It took too long and was ended.
    Late,
}

impl Fault {
    fn text(self) -> String {
        match self {
            Fault::Gone => "reading it failed. The file may be damaged, or too large".into(),
            Fault::Late => "reading it took too long and was stopped".into(),
        }
    }
}

/// Who waits for which answer. None: there will be no more.
type Waiting = Mutex<Option<HashMap<u32, Sender<(Answer, Vec<u8>)>>>>;

struct Question {
    id: u32,
    message: Vec<u8>,
    bytes: Arc<Vec<u8>>,
}

/// A process that reads. It ends when this is dropped.
struct Link {
    cell: Mutex<Cell>,
    questions: Sender<Question>,
    waiting: Arc<Waiting>,
    next: AtomicU32,
}

fn start_cell(what: For) -> Result<Cell, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    // the tests' program is the test harness
    #[cfg(test)]
    let args = {
        let test = match what {
            For::Plain => "apart::tests::process",
            For::Fonts => "apart::tests::process_with_fonts",
            For::Office => "apart::tests::process_for_office",
        };
        [test, "--exact", "--ignored", "--nocapture"]
    };
    #[cfg(not(test))]
    let args = [ARGUMENT, what.name()];
    Cell::start(&program, &args, what.memory())
}

impl Link {
    fn start(what: For) -> Result<Arc<Link>, String> {
        // not again for every picture of a page
        if let Some((when, why)) = &*lock(&REFUSED) {
            if when.elapsed() < IDLE {
                return Err(why.clone());
            }
        }
        let mut cell = match start_cell(what) {
            Ok(cell) => cell,
            Err(e) => {
                let why = format!("NotepadEX reads it only in a protected process, and {e}");
                *lock(&REFUSED) = Some((Instant::now(), why.clone()));
                return Err(why);
            }
        };
        *lock(&REFUSED) = None;
        let (mut to, from) = cell.pipes().ok_or("it has no pipes")?;
        let (questions, asked) = channel::<Question>();
        // (a process that does not read must not stop who asks)
        std::thread::spawn(move || {
            for q in asked {
                if write_frame(&mut to, q.id, &q.message, &q.bytes).is_err() {
                    return;
                }
            }
        });
        let waiting: Arc<Waiting> = Arc::new(Mutex::new(Some(HashMap::new())));
        let who = waiting.clone();
        std::thread::spawn(move || {
            let mut from = io::BufReader::new(from);
            while let Ok((id, message, bytes)) = read_frame(&mut from) {
                let Ok(answer) = postcard::from_bytes::<Answer>(&message) else {
                    break;
                };
                let one = lock(&who).as_mut().and_then(|w| w.remove(&id));
                if let Some(one) = one {
                    let _ = one.send((answer, bytes));
                }
            }
            *lock(&who) = None;
        });
        Ok(Arc::new(Link {
            cell: Mutex::new(cell),
            questions,
            waiting,
            next: AtomicU32::new(0),
        }))
    }

    fn ended(&self) -> bool {
        lock(&self.waiting).is_none()
    }

    fn idle(&self) -> bool {
        lock(&self.waiting).as_ref().is_none_or(HashMap::is_empty)
    }

    fn ask(
        &self,
        ask: &Ask,
        bytes: &Arc<Vec<u8>>,
        limit: Duration,
    ) -> Result<(Answer, Vec<u8>), Fault> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = channel();
        lock(&self.waiting)
            .as_mut()
            .ok_or(Fault::Gone)?
            .insert(id, send);
        let question = Question {
            id,
            message: postcard::to_stdvec(ask).map_err(|_| Fault::Gone)?,
            bytes: bytes.clone(),
        };
        self.questions.send(question).map_err(|_| Fault::Gone)?;
        receive.recv_timeout(limit).map_err(|e| match e {
            RecvTimeoutError::Disconnected => Fault::Gone,
            RecvTimeoutError::Timeout => {
                // it cannot be told to leave one thing be
                *lock(&self.waiting) = None;
                lock(&self.cell).kill();
                Fault::Late
            }
        })
    }
}

// ----- pictures ----------------------------------------------------------------

/// A process for pictures, if there is one, and when it was last asked.
type Shared = Mutex<Option<(Arc<Link>, Instant)>>;

/// The processes without and with fonts.
static SHARED: [Shared; 2] = [const { Mutex::new(None) }; 2];

fn pictures(fonts: bool) -> For {
    match fonts {
        true => For::Fonts,
        false => For::Plain,
    }
}

/// The process that reads pictures, started when there is none.
fn shared(fonts: bool) -> Result<Arc<Link>, String> {
    let mut place = lock(&SHARED[usize::from(fonts)]);
    if let Some((link, last)) = place.as_mut().filter(|(l, _)| !l.ended()) {
        *last = Instant::now();
        return Ok(link.clone());
    }
    *place = None;
    let link = Link::start(pictures(fonts))?;
    *place = Some((link.clone(), Instant::now()));
    let this = Arc::downgrade(&link);
    std::thread::spawn(move || retire(fonts, this));
    Ok(link)
}

/// Ends the process `this` once it has had nothing to do for [`IDLE`].
fn retire(fonts: bool, this: Weak<Link>) {
    loop {
        std::thread::sleep(IDLE / 4);
        let mut place = lock(&SHARED[usize::from(fonts)]);
        match &*place {
            Some((link, last)) if Arc::as_ptr(link) == this.as_ptr() => {
                if last.elapsed() > IDLE && link.idle() {
                    *place = None;
                    return;
                }
            }
            // another one took its place
            _ => return,
        }
    }
}

/// One of the [`TURNS`].
struct Turn;

static TAKEN: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

impl Turn {
    fn wait() -> Turn {
        let mut taken = lock(&TAKEN.0);
        while *taken >= TURNS {
            taken = TAKEN.1.wait(taken).unwrap_or_else(|e| e.into_inner());
        }
        *taken += 1;
        Turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *lock(&TAKEN.0) -= 1;
        TAKEN.1.notify_one();
    }
}

pub(super) fn about_picture(ask: Ask, bytes: &[u8]) -> Reply {
    let _turn = Turn::wait();
    let bytes = Arc::new(bytes.to_vec());
    let read = |fonts: bool| -> Reply {
        match shared(fonts)?.ask(&ask, &bytes, LIMIT) {
            // another picture may have ended it: once more, alone
            Err(Fault::Gone) => Link::start(pictures(fonts))?.ask(&ask, &bytes, LIMIT),
            done => done,
        }
        .map_err(Fault::text)
    };
    match read(false)? {
        (Answer::NeedsFonts, _) => read(true),
        done => Ok(done),
    }
}

// ----- office files --------------------------------------------------------------

/// Asks a process that is started for this question alone: what one file did
/// to its reader must not reach what is written into another.
pub(super) fn alone(ask: &Ask, bytes: &Arc<Vec<u8>>, limit: Duration) -> Reply {
    Link::start(For::Office)?
        .ask(ask, bytes, limit)
        .map_err(Fault::text)
}

// ----- PDFs --------------------------------------------------------------------

/// The process of one PDF. When it ends too early, the next question starts
/// another one.
#[derive(Default)]
pub struct PdfLink {
    /// With the versions it has open.
    link: Mutex<Option<(Arc<Link>, HashSet<u32>)>>,
    faults: AtomicU32,
}

impl PdfLink {
    fn link(&self) -> Result<Arc<Link>, String> {
        let mut place = lock(&self.link);
        if let Some((link, _)) = place.as_ref().filter(|(l, _)| !l.ended()) {
            return Ok(link.clone());
        }
        if self.faults.load(Ordering::Relaxed) >= FAULTS {
            return Err(Fault::Gone.text());
        }
        let link = Link::start(For::Plain)?;
        *place = Some((link.clone(), HashSet::new()));
        Ok(link)
    }

    fn has(&self, version: u32) -> bool {
        let place = lock(&self.link);
        (place.as_ref()).is_some_and(|(link, open)| !link.ended() && open.contains(&version))
    }

    #[cfg(test)]
    pub fn end_for_tests(&self) {
        let link = lock(&self.link).as_ref().unwrap().0.clone();
        lock(&link.cell).kill();
        while !link.ended() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn fault(&self, f: Fault) -> String {
        self.faults.fetch_add(1, Ordering::Relaxed);
        f.text()
    }

    pub fn open(
        &self,
        version: u32,
        bytes: &Arc<Vec<u8>>,
        base: Option<(u32, usize)>,
        password: &str,
    ) -> Reply {
        let link = self.link()?;
        let base = base.filter(|(b, len)| self.has(*b) && *len <= bytes.len());
        let part = match base {
            Some((_, len)) => Arc::new(bytes[len..].to_vec()),
            None => bytes.clone(),
        };
        let ask = Ask::Open {
            version,
            base: base.map(|b| b.0),
            password: password.to_string(),
        };
        let done = link.ask(&ask, &part, LIMIT).map_err(|f| self.fault(f))?;
        if let (Answer::Opened(_), Some((now, open))) = (&done.0, &mut *lock(&self.link)) {
            if Arc::ptr_eq(now, &link) {
                open.insert(version);
            }
        }
        Ok(done)
    }

    pub fn close(&self, version: u32) {
        if let Some((link, open)) = &mut *lock(&self.link) {
            if open.remove(&version) {
                // nobody waits for the answer
                let _ = link.questions.send(Question {
                    id: u32::MAX,
                    message: postcard::to_stdvec(&Ask::Close(version)).unwrap_or_default(),
                    bytes: Arc::default(),
                });
            }
        }
    }

    pub fn ask(
        &self,
        version: u32,
        bytes: &Arc<Vec<u8>>,
        ask: Ask,
        with: Vec<u8>,
        limit: Duration,
        password: &str,
    ) -> Reply {
        if !self.has(version) {
            if let (Answer::Failed(e), _) = self.open(version, bytes, None, password)? {
                return Err(e);
            }
        }
        self.link()?
            .ask(&ask, &Arc::new(with), limit)
            .map_err(|f| self.fault(f))
    }
}
