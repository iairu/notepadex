//! Notepad++ plugins in processes of their own, seen from NotepadEX.
//!
//! Such a plugin runs in a second NotepadEX program without a window
//! ([`super::apart`]). When it crashes, that program ends and NotepadEX
//! goes on. The two talk with `WM_COPYDATA`, which carries bytes from one
//! process to another. Windows delivers it even while the receiver itself
//! waits for an answer, so a plugin that is being called can ask NotepadEX
//! something, as it can with the messages of Notepad++.
//!
//! * [`note`] has the plugin do something when it comes to it, and [`call`]
//!   waits until it is done. Either way it is put in a queue ([`late`]),
//!   which the plugin empties itself: a busy plugin holds up only those who
//!   want something of it.
//! * While NotepadEX waits, and between frames, the plugin's questions arrive
//!   at [`proc`] and are answered from the App.
//!
//! NotepadEX does nothing to a plugin's windows that would make it wait for
//! the plugin's thread or have that ask something in the middle of it: the
//! plugin is told, and does it.

use super::late::{self, Once, Queue, Task};
use super::limit;
use super::win::{self, wide, ScNotification};
use super::wire::Writer;
use crate::app::App;
use nex_fence::Folder;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::io::AsRawHandle as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// What a `WM_COPYDATA` is: the low byte of `dwData`; the rest is the
/// number of the call or question it belongs to.
pub mod kind {
    // to the plugin
    pub const LOAD: usize = 1;
    pub const IDS: usize = 2;
    pub const NOTIFY: usize = 3;
    pub const MESSAGE: usize = 4;
    pub const COMMAND: usize = 5;
    /// What happened to one of its panels (dockingResource.h).
    pub const DOCKED: usize = 6;
    pub const QUIT: usize = 7;
    pub const ANSWER: usize = 8;
    /// Where its windows go: that of the main window, and the two editors.
    pub const PLACE: usize = 9;
    /// One of its panels gets the size of the window it is in.
    pub const FIT: usize = 10;
    /// All that waits for it, while it waits for an answer.
    pub const TASKS: usize = 11;
    // from the plugin
    pub const HELLO: usize = 20;
    pub const ASK: usize = 21;
    pub const DONE: usize = 22;
    /// A question that may get [`super::BUSY`] for an answer.
    pub const ASK_PATIENTLY: usize = 23;
    /// It has done all it had to: what is next?
    pub const FETCH: usize = 24;
}

/// NotepadEX cannot answer now, but soon. No message gives this.
pub const BUSY: isize = isize::MIN + 0x4E45;

/// Posted to a plugin's process: paint on the views ([`super::ink`]).
pub const PAINT: u32 = WM_APP + 1;
/// The same: there is something to fetch.
pub const TASKS: u32 = WM_APP + 2;

/// The argument that makes this program a plugin's process.
pub const ARGUMENT: &str = "--notepad++-plugin";
/// The variable that says to it that it may connect to some sites only.
pub const SITES: &str = "NOTEPADEX_PLUGIN_SITES";

/// How long a plugin may do nothing before the user is asked about it.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long the process may take to start. A limited one waits until its
/// folders are opened to it, which takes a while for a large project.
const START: Duration = Duration::from_secs(20);
const START_LIMITED: Duration = Duration::from_secs(180);
/// How long a file is not asked about again that the user refused.
const REFUSED: Duration = Duration::from_secs(30);

/// By plugin, files, and whether it is to save them.
type Answers = HashMap<(u32, String, bool), (bool, Instant)>;

/// A plugin's process.
struct Peer {
    /// The process that was started, whose number stands for the plugin.
    process: std::process::Child,
    /// The one with the plugin's windows. A limited plugin has another one:
    /// that which was started keeps its limits (crate nex-fence).
    windows: u32,
    /// What the process says to be known by, until it did.
    pass: String,
    dll: PathBuf,
    /// The folders of a limited plugin, besides those of the workspace.
    limits: Option<Vec<Folder>>,
    /// What it complained of while it started.
    errors: Arc<Mutex<String>>,
    /// Its window that takes messages. Null until it said hello.
    control: HWND,
    /// What it has to do.
    queue: Queue,
    /// Where its windows were last put.
    placed: Vec<[i32; 4]>,
    /// The App knows that it ended.
    buried: bool,
}

thread_local! {
    static PEERS: RefCell<Vec<Peer>> = const { RefCell::new(Vec::new()) };
    /// Where plugins send their questions.
    static CONTROL: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    /// The results of calls that are done.
    static DONE: RefCell<HashMap<usize, Vec<u8>>> = RefCell::new(HashMap::new());
    static NEXT: Cell<usize> = const { Cell::new(1) };
    /// How many messages of plugins were lost to an error in [`arrived`].
    static LOST: Cell<usize> = const { Cell::new(0) };
    /// The plugins that were told to paint and did not send it yet.
    static PAINTING: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// The plugins whose questions are being answered: they wait, and take
    /// only what is sent to them.
    static ASKING: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// What the user said about files of limited plugins, and when.
    static SAID: RefCell<Answers> = RefCell::new(HashMap::new());
}

/// Looks at the plugins. `f` must not send anything or change a window: the
/// plugin could ask something, and that looks here too. Should it happen all
/// the same, the question gets no answer.
fn peers<R>(f: impl FnOnce(&mut Vec<Peer>) -> R) -> Option<R> {
    PEERS.with(|p| {
        let p = p.try_borrow_mut();
        debug_assert!(p.is_ok(), "the list of plugins is in use");
        Some(f(&mut *p.ok()?))
    })
}

fn peer<R>(pid: u32, f: impl FnOnce(&mut Peer) -> R) -> Option<R> {
    peers(|p| p.iter_mut().find(|p| p.process.id() == pid).map(f)).flatten()
}

/// Sends bytes to a window of another process; what its procedure gives.
/// None when it did not take them in time.
pub fn send(
    to: HWND,
    from: HWND,
    kind: usize,
    id: usize,
    bytes: &[u8],
    wait: Option<Duration>,
) -> Option<isize> {
    let data = COPYDATASTRUCT {
        dwData: kind | id << 8,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    let l = &raw const data as isize;
    // SAFETY: the data lives until the message is taken; Windows copies it.
    unsafe {
        let Some(wait) = wait else {
            return Some(SendMessageW(to, WM_COPYDATA, from as usize, l));
        };
        let mut r = 0usize;
        let ms = wait.as_millis() as u32;
        let ok = SendMessageTimeoutW(
            to,
            WM_COPYDATA,
            from as usize,
            l,
            SMTO_NORMAL,
            ms,
            &raw mut r,
        );
        (ok != 0).then_some(r as isize)
    }
}

/// The bytes of a `WM_COPYDATA`: kind, number and content.
///
/// # Safety
/// `l` is that of a `WM_COPYDATA`.
pub unsafe fn received(l: LPARAM) -> Option<(usize, usize, Vec<u8>)> {
    let d = (l as *const COPYDATASTRUCT).as_ref()?;
    let bytes = if d.lpData.is_null() {
        Vec::new()
    } else {
        std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize).to_vec()
    };
    Some((d.dwData & 0xFF, d.dwData >> 8, bytes))
}

/// A window that only gets messages, with the procedure `f`.
pub fn message_window(class: &str, f: WNDPROC) -> HWND {
    let class = wide(class);
    // SAFETY: a plain window class and a window of it.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = f;
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    }
}

/// The process that made `window`.
fn maker(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: any handle may be asked about.
    unsafe { GetWindowThreadProcessId(window, &raw mut pid) };
    pid
}

/// The number of the plugin that `window` belongs to.
fn plugin_of(window: HWND) -> Option<u32> {
    let pid = maker(window);
    peers(|p| {
        let found = p.iter().find(|p| p.windows == pid && !p.buried)?;
        Some(found.process.id())
    })?
}

/// A process says that it is ready, with its pass.
fn greeted(from: HWND, bytes: &[u8]) -> Option<()> {
    let mut r = super::wire::Reader(bytes);
    let pass = r.text().filter(|p| !p.is_empty())?;
    peers(|p| {
        let p = p.iter_mut().find(|p| p.pass == pass)?;
        p.pass.clear();
        p.windows = maker(from);
        p.control = from;
        Some(())
    })?
}

/// A question of plugin `pid` is being answered, as long as this lives.
struct Asking;

impl Asking {
    fn new(pid: u32) -> Asking {
        ASKING.with(|a| a.borrow_mut().push(pid));
        Asking
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        ASKING.with(|a| a.borrow_mut().pop());
    }
}

/// What plugins send: they are ready, a call is done, or a question.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg != WM_COPYDATA {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    crate::crash::always("plugin connection", || arrived(hwnd, w as HWND, l)).unwrap_or_else(|| {
        LOST.with(|n| n.set(n.get() + 1));
        0
    })
}

/// Takes a `WM_COPYDATA` of `from`.
unsafe fn arrived(hwnd: HWND, from: HWND, l: LPARAM) -> LRESULT {
    let Some((kind, id, bytes)) = received(l) else {
        return 0;
    };
    if kind == kind::HELLO {
        return greeted(from, &bytes).is_some() as isize;
    }
    let Some((pid, control)) = plugin_of(from).and_then(|p| Some((p, peer(p, |p| p.control)?)))
    else {
        return 0;
    };
    match kind {
        kind::DONE => {
            DONE.with(|d| d.borrow_mut().insert(id, bytes));
            1
        }
        kind::FETCH => {
            let tasks = peer(pid, |p| p.queue.fetch()).unwrap_or_default();
            if !tasks.is_empty() {
                send(control, hwnd, kind::ANSWER, id, &late::pack(&tasks), None);
            }
            tasks.len() as isize
        }
        // in the middle of a frame, which a plugin that is behind can meet
        kind::ASK_PATIENTLY if win::is_busy() => BUSY,
        kind::ASK | kind::ASK_PATIENTLY => {
            let _asking = Asking::new(pid);
            if !may(pid, &bytes) {
                return 0;
            }
            if super::wire::Reader(&bytes).number() == Some(super::wire::ask::INK) {
                PAINTING.with(|p| p.borrow_mut().retain(|p| *p != pid));
            }
            let (r, out) =
                win::with_app(|app| super::host::asked(app, pid, &bytes)).unwrap_or_default();
            if !out.is_empty() {
                send(control, hwnd, kind::ANSWER, id, &out, None);
            }
            r
        }
        _ => 0,
    }
}

/// Whether a limited plugin may have NotepadEX do what `question` says. The
/// user is asked about files that it could not open itself.
fn may(pid: u32, question: &[u8]) -> bool {
    let Some(Some(mut folders)) = peer(pid, |p| p.limits.clone()) else {
        return true;
    };
    let Some(wish) = limit::files(question) else {
        return true;
    };
    let known = win::with_app(|app| {
        folders.extend(workspace(app).into_iter().map(writable));
        let open = |path: &str| {
            app.tabs.iter().any(|t| match &t.doc.path {
                // (a server is not asked about its file)
                Some(p) if limit::on_network(path) => {
                    p.to_string_lossy().eq_ignore_ascii_case(path)
                }
                Some(p) => super::host::same_path(p, path),
                None => t.untitled == path,
            })
        };
        let covered =
            |path: &str, write| open(path) || limit::covered(&folders, Path::new(path), write);
        let mut missing = Vec::new();
        if !covered(&wish.path, wish.write) {
            missing.push(wish.path.clone());
        } else if wish.session {
            let files = super::host::session_files(&wish.path).unwrap_or_default();
            missing.extend(files.into_iter().filter(|f| !covered(f, false)));
        }
        missing
    });
    // (without the App the question gets no answer either)
    let Some(missing) = known else { return false };
    let Some(first) = missing.first() else {
        return true;
    };
    // a session is asked about once, for all that is in it
    let about = missing.join("\n");
    let key = (pid, about, wish.write);
    let said = SAID.with(|s| s.borrow().get(&key).copied());
    if let Some((yes, at)) = said {
        if yes || at.elapsed() < REFUSED {
            return yes;
        }
    }
    let name = peer(pid, |p| name(&p.dll)).unwrap_or_default();
    let what = if wish.write { "save" } else { "open" };
    let more = match missing.len() - 1 {
        0 => String::new(),
        n => format!("\nand {n} more"),
    };
    let yes = yes_or_no(&format!(
        "The plugin {name} wants to {what} this file:\n\n{first}{more}\n\nThe plugin is limited to your workspace and its own files. Allow it?"
    ));
    SAID.with(|s| s.borrow_mut().insert(key, (yes, Instant::now())));
    yes
}

fn writable(path: PathBuf) -> Folder {
    Folder { path, write: true }
}

/// The folders of the workspace, which limited plugins open. Not those of
/// single files: Downloads would be one.
pub fn workspace(app: &App) -> Vec<PathBuf> {
    app.panels.folders.clone()
}

/// Whether the plugin with this number is limited.
pub fn is_limited(pid: u32) -> bool {
    peer(pid, |p| p.limits.is_some()) == Some(true)
}

/// Whether NotepadEX runs as an administrator. Windows lets no window of
/// a program with fewer rights, as a limited one is, belong to it then.
pub fn is_admin() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = std::ptr::null_mut();
    let mut found = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut size = 0;
    // SAFETY: the calls fill in what they are given; the handle is closed.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
            return false;
        }
        GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut found).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &raw mut size,
        );
        CloseHandle(token);
    }
    found.TokenIsElevated != 0
}

/// The command for a limited plugin, and the folders it may open.
fn limited(exe: &Path, dll: &Path, work: &[PathBuf]) -> Result<(Command, Vec<Folder>), String> {
    let settings = nex_fence::settings();
    let id = limit::id(dll);
    if is_admin() {
        return Err("It is limited in File > Program Access, which does not work while NotepadEX runs as administrator.".into());
    }
    let plugins = dll.parent().and_then(Path::parent);
    let plugins: Vec<PathBuf> = plugins.map(Path::to_path_buf).into_iter().collect();
    let write: Vec<PathBuf> = [super::config_dir()]
        .into_iter()
        .chain(work.iter().cloned())
        .collect();
    let needs = nex_fence::Needs {
        read: plugins.clone(),
        write,
        ..Default::default()
    };
    let mut cmd = nex_fence::command(nex_fence::Kind::Plugin, &id, &id, exe, &needs)?;
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_none_or(nex_fence::is_secret) {
            cmd.env_remove(name);
        }
    }
    let key = nex_fence::key(nex_fence::Kind::Plugin, &id);
    if settings.sites.contains_key(&key) {
        cmd.env(SITES, "1");
    }
    let read = plugins
        .into_iter()
        .chain(exe.parent().map(Path::to_path_buf));
    let mut may: Vec<Folder> = read.map(|path| Folder { path, write: false }).collect();
    may.push(writable(super::config_dir()));
    may.extend(settings.folders);
    Ok((cmd, may))
}

/// Whether `dll` is limited when it starts now, or does not start at all:
/// one that may only connect to some sites never runs without that limit.
fn starts_limited(dll: &Path) -> bool {
    let s = nex_fence::settings();
    let id = limit::id(dll);
    let key = nex_fence::key(nex_fence::Kind::Plugin, &id);
    limit::wanted(&s, dll)
        && (s.sites.contains_key(&key) || nex_fence::is_fenced(nex_fence::Kind::Plugin, &id))
}

/// A word nobody else knows.
fn new_pass() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// Starts the process for the plugin `dll`: `hello` waits for it. `work`:
/// the folders of the workspace.
pub fn start(main: HWND, dll: &Path, work: &[PathBuf]) -> Result<u32, String> {
    if CONTROL.with(|c| c.get()).is_null() {
        CONTROL.with(|c| c.set(message_window("NotepadEXPlugins", Some(proc))));
    }
    let control = CONTROL.with(|c| c.get());
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (mut cmd, limits) = if starts_limited(dll) {
        let (mut cmd, may) = limited(&exe, dll, work)?;
        cmd.stderr(Stdio::piped());
        (cmd, Some(may))
    } else {
        (Command::new(exe), None)
    };
    let pass = new_pass()?;
    let mut process = cmd
        .arg(ARGUMENT)
        .arg((control as usize).to_string())
        .arg((main as usize).to_string())
        .arg(&pass)
        .arg(dll)
        .spawn()
        .map_err(|e| e.to_string())?;
    let errors = Arc::new(Mutex::new(String::new()));
    if let Some(from) = process.stderr.take() {
        let errors = errors.clone();
        std::thread::spawn(move || keep_errors(from, &errors));
    }
    let pid = process.id();
    peers(|p| {
        p.push(Peer {
            process,
            windows: 0,
            pass,
            dll: dll.to_path_buf(),
            limits,
            errors,
            control: std::ptr::null_mut(),
            queue: Queue::default(),
            placed: Vec::new(),
            buried: false,
        })
    });
    Ok(pid)
}

/// Reads what a process complains of, so that it never waits for that. The
/// first of it is kept.
fn keep_errors(mut from: impl std::io::Read, errors: &Mutex<String>) {
    let mut part = [0; 1024];
    while let Ok(n @ 1..) = from.read(&mut part) {
        let mut all = errors.lock().unwrap_or_else(|e| e.into_inner());
        if all.len() < 2000 {
            all.push_str(&String::from_utf8_lossy(&part[..n]));
        }
    }
}

/// Waits until the process takes calls.
pub fn hello(pid: u32) -> Result<(), String> {
    let ready = || peer(pid, |p| !p.control.is_null()) == Some(true);
    let limited = is_limited(pid);
    let time = if limited { START_LIMITED } else { START };
    if wait(pid, &ready, Some(time)) {
        return Ok(());
    }
    stop(pid);
    if !limited {
        return Err("Its process did not start.".into());
    }
    let errors = peer(pid, |p| p.errors.clone()).unwrap_or_default();
    let errors = errors.lock().unwrap_or_else(|e| e.into_inner());
    Err(format!(
        "Its process did not start with the limits of File > Program Access. {}",
        errors.trim()
    ))
}

/// Waits until `until` holds, answering the plugin's questions. False when
/// the process ended first, or after `limit`.
fn wait(pid: u32, until: &dyn Fn() -> bool, limit: Option<Duration>) -> bool {
    let Some(process) = peer(pid, |p| p.process.as_raw_handle() as HANDLE) else {
        return false;
    };
    let since = Instant::now();
    let mut ask_at = PATIENCE;
    let mut sent = false;
    loop {
        if until() {
            return true;
        }
        let gone = since.elapsed();
        // a dialog of it may look for its own messages only, and never see
        // the one that waits: what is sent it does get
        if !sent && gone > Duration::from_secs(2) {
            sent = true;
            let waits = |p: &mut Peer| (!p.queue.is_fetched()).then_some(p.control);
            if let Some(control) = peer(pid, waits).flatten().filter(|c| !c.is_null()) {
                // SAFETY: a message without memory, that is not waited for.
                unsafe { SendNotifyMessageW(control, TASKS, 0, 0) };
            }
        }
        if limit.is_some_and(|l| gone > l) {
            return false;
        }
        // A plugin that takes its time, maybe because it shows a dialog: the
        // window goes on as it does while a native dialog is open.
        let all = gone > Duration::from_millis(300);
        // SAFETY: the usual message loop of this thread.
        unsafe {
            let ended = MsgWaitForMultipleObjectsEx(
                1,
                &raw const process,
                100,
                if all { QS_ALLINPUT } else { QS_SENDMESSAGE },
                MWMO_INPUTAVAILABLE,
            ) == 0;
            let mut m: MSG = std::mem::zeroed();
            if all {
                // Not until none is left: a window that is always being
                // drawn again would keep the time from being looked at.
                let turn = Instant::now();
                while turn.elapsed() < Duration::from_millis(50)
                    && PeekMessageW(&raw mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0
                {
                    if m.message == WM_QUIT {
                        PostQuitMessage(m.wParam as i32);
                        return until();
                    }
                    TranslateMessage(&raw const m);
                    DispatchMessageW(&raw const m);
                    if until() {
                        return true;
                    }
                }
            } else {
                // only messages that were sent
                let sent = PM_NOREMOVE | QS_SENDMESSAGE << 16;
                PeekMessageW(&raw mut m, std::ptr::null_mut(), 0, 0, sent);
            }
            if ended {
                return until();
            }
        }
        if limit.is_none() && gone > ask_at {
            if !responds(pid) && !until() && ask_to_stop(pid) {
                stop(pid);
                return false;
            }
            ask_at = since.elapsed() + PATIENCE * 3;
        }
    }
}

/// Whether the plugin looks at its messages: one that shows a dialog does.
fn responds(pid: u32) -> bool {
    let Some(control) = peer(pid, |p| p.control) else {
        return false;
    };
    let mut r = 0usize;
    // SAFETY: a message without a meaning.
    unsafe { SendMessageTimeoutW(control, WM_NULL, 0, 0, SMTO_NORMAL, 1000, &raw mut r) != 0 }
}

fn ask_to_stop(pid: u32) -> bool {
    let name = peer(pid, |p| name(&p.dll)).unwrap_or_default();
    yes_or_no(&format!(
        "The plugin {name} is not responding. Stop it?\n\nYour documents are not affected."
    ))
}

/// Asks the user. Somebody who types on while the box opens says no.
fn yes_or_no(text: &str) -> bool {
    let (text, title) = (wide(text), wide("NotepadEX"));
    // SAFETY: a message box, which shows although the window is busy.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_SETFOREGROUND | MB_TASKMODAL,
        ) == IDYES
    }
}

pub fn name(dll: &Path) -> String {
    dll.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Ends the process at once.
pub fn stop(pid: u32) {
    peer(pid, |p| {
        let _ = p.process.kill();
        let _ = p.process.wait();
    });
}

fn alive(pid: u32) -> bool {
    peer(pid, |p| matches!(p.process.try_wait(), Ok(None))) == Some(true)
}

/// Has the plugin do something, and waits for the result. None when its
/// process ended, or the result may be lost to an error in NotepadEX. Call it within [`win::call`].
pub fn call(pid: u32, kind: usize, bytes: &[u8]) -> Option<Vec<u8>> {
    let control = peer(pid, |p| p.control).filter(|c| !c.is_null())?;
    if !alive(pid) {
        return None;
    }
    let id = NEXT.with(|n| n.replace(n.get() + 1));
    if kind == kind::COMMAND {
        // its dialogs may come to the front
        // SAFETY: any process may be named.
        unsafe { AllowSetForegroundWindow(peer(pid, |p| p.windows).unwrap_or(pid)) };
    }
    let task = Task {
        kind,
        id,
        bytes: bytes.to_vec(),
    };
    if ASKING.with(|a| a.borrow().contains(&pid)) {
        // it waits for an answer, and does not come for this before it got
        // that: all there is to do is handed over
        let mut tasks = peer(pid, |p| p.queue.fetch()).unwrap_or_default();
        tasks.push(task);
        let us = CONTROL.with(|c| c.get());
        let tasks = late::pack(&tasks);
        send(control, us, kind::TASKS, 0, &tasks, Some(PATIENCE));
    } else {
        push(pid, task, Once::No);
    }
    let lost = LOST.with(|n| n.get());
    let done = || DONE.with(|d| d.borrow().contains_key(&id)) || LOST.with(|n| n.get()) != lost;
    wait(pid, &done, None);
    DONE.with(|d| d.borrow_mut().remove(&id))
}

/// Puts something in the plugin's queue and leaves it a message.
fn push(pid: u32, task: Task, once: Once) {
    let now = Instant::now();
    let tell = |p: &mut Peer| {
        let tell = !p.buried && p.queue.push(task, once, now);
        tell.then_some(p.control)
    };
    if let Some(control) = peer(pid, tell).flatten().filter(|c| !c.is_null()) {
        // SAFETY: a message without memory, to a window that may be gone.
        unsafe { PostMessageW(control, TASKS, 0, 0) };
    }
}

/// Has the plugin do something when it comes to it, after all it was told
/// before.
pub fn note(pid: u32, kind: usize, bytes: Vec<u8>, once: Once) {
    push(pid, Task { kind, id: 0, bytes }, once);
}

/// Gives plugins until `limit` to do what they were told. One that needs
/// longer is not waited for again until it is done with it. Call it within
/// [`win::call`].
pub fn catch_up(limit: Duration) {
    let at_it = |p: &Peer| !p.buried && !p.queue.is_done();
    serve_while(limit, &|| {
        peers(|p| p.iter().any(|p| at_it(p) && !p.queue.is_behind())) == Some(true)
    });
    peers(|p| p.iter_mut().for_each(|p| p.queue.time_is_over()));
}

/// Whether the plugin did not get done with what it was told in the time
/// for that.
pub fn is_behind(pid: u32) -> bool {
    peer(pid, |p| p.queue.is_behind()) == Some(true)
}

/// Has the plugin that `client` belongs to give that window the size of the
/// one it is in. False when it is not of another process.
pub fn fit(client: HWND) -> bool {
    let Some(pid) = owner(client) else {
        return false;
    };
    let bytes = Writer::default().number(client as isize).0;
    note(pid, kind::FIT, bytes, Once::Same);
    true
}

/// Tells the plugin that a view was painted, without waiting for it: it asks
/// what there is to paint on when it comes to that.
pub fn paint(pid: u32) {
    if let Some(control) = peer(pid, |p| p.control).filter(|c| !c.is_null()) {
        PAINTING.with(|p| p.borrow_mut().push(pid));
        // SAFETY: a message without memory, to a window that may be gone.
        unsafe { PostMessageW(control, PAINT, 0, 0) };
    }
}

/// Answers questions until the plugins `pids` have painted, but no longer
/// than `limit`. Call it within [`win::call`].
pub fn serve(pids: &[u32], limit: Duration) {
    serve_while(limit, &|| {
        PAINTING.with(|p| p.borrow().iter().any(|p| pids.contains(p)))
    });
}

/// Answers questions while `busy`, but no longer than `limit`.
fn serve_while(limit: Duration, busy: &dyn Fn() -> bool) {
    let since = Instant::now();
    while busy() {
        let left = limit.saturating_sub(since.elapsed()).as_millis() as u32;
        if left == 0 {
            return;
        }
        // SAFETY: only messages that were sent are looked at; they are
        // answered within PeekMessageW.
        unsafe {
            let none = std::ptr::null();
            MsgWaitForMultipleObjectsEx(0, none, left, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
            let mut m: MSG = std::mem::zeroed();
            let sent = PM_NOREMOVE | QS_SENDMESSAGE << 16;
            PeekMessageW(&raw mut m, std::ptr::null_mut(), 0, 0, sent);
        }
    }
}

/// `beNotified` of the plugin. `from`: 0 the main window, 1 and 2 the
/// editors. `wait`: until the plugin is done with it.
pub fn notify(pid: u32, from: isize, n: &ScNotification, wait: bool) {
    // SAFETY: a structure without padding that matters, read as bytes; its
    // text is as long as it says, and that of the other notifications ends
    // with a NUL.
    let bytes = unsafe {
        let raw = std::slice::from_raw_parts(
            (&raw const *n).cast::<u8>(),
            std::mem::size_of::<ScNotification>(),
        );
        let text = match n.nmhdr.code {
            super::msgs::NPPN_CMDLINEPLUGINMSG if from == 0 => {
                win::from_wide(n.nmhdr.id_from as *const u16).into_bytes()
            }
            super::msgs::SCN_MODIFIED if !n.text.is_null() => {
                std::slice::from_raw_parts(n.text, n.length.max(0) as usize).to_vec()
            }
            _ => super::sci::c_str(n.text as isize).to_vec(),
        };
        Writer::default()
            .number(from)
            .bytes(raw)
            .number(!n.text.is_null() as isize)
            .bytes(&text)
    };
    if wait {
        call(pid, kind::NOTIFY, &bytes.0);
        return;
    }
    // a plugin that is behind hears once that the view changed
    let once = match n.nmhdr.code {
        super::msgs::SCN_UPDATEUI if from != 0 => Once::Same,
        _ => Once::No,
    };
    note(pid, kind::NOTIFY, bytes.0, once);
    if peer(pid, |p| p.queue.is_full()) == Some(true) {
        let done = || peer(pid, |p| p.queue.is_done()) != Some(false);
        self::wait(pid, &done, None);
    }
}

/// The number of the plugin that window `w` belongs to, if it has a process
/// of its own.
pub fn owner(w: HWND) -> Option<u32> {
    plugin_of(w)
}

/// The plugins whose processes ended since the last time.
pub fn ended() -> Vec<u32> {
    let mut out = Vec::new();
    peers(|p| {
        for p in p.iter_mut().filter(|p| !p.buried) {
            if !matches!(p.process.try_wait(), Ok(None)) {
                p.buried = true;
                out.push(p.process.id());
            }
        }
    });
    out
}

/// Has the plugins lay the windows they take for Notepad++ over the real one:
/// `views` are the places of the editors in it. Dialogs are centred on them
/// and lists placed by them.
///
/// They move them themselves. Moved from here, NotepadEX would wait for the
/// plugin, whose window belongs to the main window, and the plugin asks where
/// the editor is now before it goes on.
pub fn place(main: HWND, views: &[[i32; 4]]) {
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: the main window.
    let window = unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(main, &raw mut r);
        ClientToScreen(main, &raw mut at);
        [at.x, at.y, r.right, r.bottom]
    };
    let places: Vec<[i32; 4]> = std::iter::once(window)
        .chain(views.iter().copied())
        .collect();
    let moved: Vec<u32> = peers(|p| {
        p.iter_mut()
            .filter(|p| !p.buried && !p.control.is_null() && p.placed != places)
            .map(|p| {
                p.placed.clone_from(&places);
                p.process.id()
            })
            .collect()
    })
    .unwrap_or_default();
    let numbers = places.iter().flatten();
    let bytes = numbers.fold(Writer::default(), |w, n| w.number(*n as isize));
    for pid in moved {
        note(pid, kind::PLACE, bytes.0.clone(), Once::Kind);
    }
}

/// NotepadEX ends: the processes have a moment to do so too.
pub fn quit() {
    let pids: Vec<u32> = peers(|p| p.iter().map(|p| p.process.id()).collect()).unwrap_or_default();
    for &pid in pids.iter().filter(|p| alive(**p)) {
        call(pid, kind::QUIT, &[]);
    }
    let until = Instant::now() + Duration::from_secs(2);
    for pid in pids {
        while alive(pid) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        stop(pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugin whose window takes messages, but which never comes for them.
    fn plugin(control: HWND) -> u32 {
        let mut waits = Command::new("cmd");
        waits.args(["/c", "pause"]).stdin(Stdio::piped());
        let process = waits.stdout(Stdio::null()).spawn().unwrap();
        let pid = process.id();
        peers(|p| {
            p.push(Peer {
                process,
                windows: std::process::id(),
                pass: String::new(),
                dll: PathBuf::new(),
                limits: None,
                errors: Arc::default(),
                control,
                queue: Queue::default(),
                placed: Vec::new(),
                buried: false,
            })
        });
        pid
    }

    /// The window of a plugin is moved by the plugin, and a plugin that does
    /// nothing holds up one frame only.
    #[test]
    fn a_plugin_that_does_nothing() {
        win::register_class("LinkTest", DefWindowProcW);
        let main = win::window("LinkTest", WS_POPUP, std::ptr::null_mut());
        let pid = plugin(message_window("LinkTestControl", Some(DefWindowProcW)));
        for width in [500, 400, 400] {
            place(main, &[[0, 0, width, 100], [0, 0, width + 1, 100]]);
        }
        let limit = Duration::from_millis(200);
        let began = Instant::now();
        catch_up(limit);
        assert!(began.elapsed() >= limit / 2 && is_behind(pid));
        let began = Instant::now();
        let n = ScNotification::new(std::ptr::null_mut(), 0, super::super::msgs::SCN_UPDATEUI);
        for _ in 0..100 {
            notify(pid, 1, &n, false);
            catch_up(limit);
        }
        assert!(began.elapsed() < limit, "typing goes on");
        let tasks = peer(pid, |p| p.queue.fetch()).unwrap();
        let kinds: Vec<usize> = tasks.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, [kind::PLACE, kind::NOTIFY]);
        let mut r = super::super::wire::Reader(&tasks[0].bytes);
        let numbers: Vec<isize> = std::iter::from_fn(|| r.number()).collect();
        assert_eq!(numbers[4..], [0, 0, 400, 100, 0, 0, 401, 100]);
        // it comes back: all is done
        peer(pid, |p| p.queue.fetch());
        assert!(!is_behind(pid));
        // a call to one that ended does not wait
        stop(pid);
        assert_eq!(call(pid, kind::COMMAND, &[]), None);
        peers(|p| p.clear());
        // SAFETY: the window of this test.
        unsafe { DestroyWindow(main) };
    }
}
