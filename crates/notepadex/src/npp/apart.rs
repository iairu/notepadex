//! The process a Notepad++ plugin runs in, unless it has to be inside
//! NotepadEX: loads the DLL, and stands in for Notepad++.
//!
//! The plugin gets the handles of three windows of this process: one that
//! looks like the main window of Notepad++ (never shown, it lies over the
//! real one and belongs to it, so that dialogs come in front of that) and
//! its two Scintilla children. What the plugin sends them goes to NotepadEX
//! ([`super::wire`]), which answers from the App ([`super::link`]).

use super::ink;
use super::ink_window;
use super::late::{self, Task};
use super::link::{kind, message_window, received, send, ARGUMENT, BUSY, PAINT, SITES, TASKS};
use super::msgs::*;
use super::own;
use super::own_window;
use super::sci::{has_old_range, widen_range};
use super::win::{self, from_wide, to_wide, wide, DockData, Loaded, NppData, ScNotification};
use super::wire::{self, ask as asks, Picture, Reader, Writer};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SetErrorMode, SetUnhandledExceptionFilter, EXCEPTION_POINTERS, SEM_FAILCRITICALERRORS,
    SEM_NOGPFAULTERRORBOX,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, OpenProcess, TerminateProcess, WaitForSingleObject,
    INFINITE, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// `SCI_GETCHARACTERPOINTER`: the text a view had when it was last asked for.
#[derive(Default)]
struct Text {
    /// The document and its revision.
    of: (isize, isize),
    /// With a NUL.
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Plugin {
    dll: PathBuf,
    loaded: Option<Loaded>,
    /// The windows it was given.
    npp: HWND,
    /// The two editors.
    sci: [HWND; 2],
    texts: HashMap<usize, Text>,
    pictures: HashMap<usize, Picture>,
    /// Its panels as it registered them.
    docked: Vec<DockData>,
}

thread_local! {
    static PLUGIN: RefCell<Plugin> = RefCell::new(Plugin::default());
    /// NotepadEX: where questions go, and its main window.
    static ASK_AT: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static MAIN: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static CONTROL: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static NEXT: Cell<usize> = const { Cell::new(1) };
    static ANSWERS: RefCell<HashMap<usize, Vec<u8>>> = RefCell::new(HashMap::new());
    /// What NotepadEX wants done, and was not begun yet.
    static WAITING: RefCell<VecDeque<Task>> = const { RefCell::new(VecDeque::new()) };
    /// How much of that is being done now, one inside the other.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// The plugin is being told of a typed character (`SCN_CHARADDED`).
    static TYPED: Cell<bool> = const { Cell::new(false) };
    /// NotepadEX knows that the plugin took over the window.
    static TOLD: Cell<bool> = const { Cell::new(false) };
}

static THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn plugin<R>(f: impl FnOnce(&mut Plugin) -> R) -> R {
    PLUGIN.with(|p| f(&mut p.borrow_mut()))
}

/// The process of a plugin, if that is what this program was started for.
pub fn run_if_asked() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let [argument, ask_at, main, pass, dll] = &args[..] else {
        return;
    };
    if argument != ARGUMENT {
        return;
    }
    let window = |a: &std::ffi::OsStr| a.to_str().and_then(|a| a.parse::<usize>().ok());
    let (Some(ask_at), Some(main)) = (window(ask_at), window(main)) else {
        std::process::exit(2);
    };
    let pass = pass.to_string_lossy().into_owned();
    run(ask_at as HWND, main as HWND, &pass, dll.into())
}

/// Ends this process when the one that made `window` ends: nobody is left
/// to work for.
fn end_with(window: HWND) {
    // SAFETY: a process and a window that are only looked at.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, &raw mut pid);
        let parent = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) as usize;
        let window = window as usize;
        std::thread::spawn(move || {
            if parent != 0 {
                WaitForSingleObject(parent as _, INFINITE);
            } else {
                // a limited plugin runs as another user, who may not open
                // the process
                while IsWindow(window as HWND) != 0 {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
            TerminateProcess(GetCurrentProcess(), 0);
        });
    }
}

/// The plugin may connect to some sites only: Windows' own functions are
/// told of the proxy it has to go through.
fn use_proxy() {
    let limited = std::env::var_os(SITES).is_some();
    // SAFETY: no other thread looks at the variables yet.
    unsafe { std::env::remove_var(SITES) };
    let url = std::env::var("HTTPS_PROXY").unwrap_or_default();
    let proxy = super::door::Proxy::from_url(&url).filter(|_| limited);
    if let Some(port) = proxy.and_then(|p| super::door::open(p, super::door::is_own).ok()) {
        super::door::use_for_windows(port);
    }
}

/// A crash ends this process at once, without a message: NotepadEX says what
/// happened.
unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    let code = info
        .as_ref()
        .and_then(|i| i.ExceptionRecord.as_ref())
        .map_or(1, |r| r.ExceptionCode as u32);
    TerminateProcess(GetCurrentProcess(), code);
    1
}

fn run(ask_at: HWND, main: HWND, pass: &str, dll: PathBuf) -> ! {
    use_proxy();
    ASK_AT.with(|a| a.set(ask_at));
    MAIN.with(|m| m.set(main));
    // SAFETY: the setup of a process with windows; the main window of
    // NotepadEX is only named as the owner of one.
    unsafe {
        THREAD.store(GetCurrentThreadId(), std::sync::atomic::Ordering::Relaxed);
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        SetUnhandledExceptionFilter(Some(crashed));
        // as the window of NotepadEX, or panels would have another size
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    end_with(ask_at);
    win::init_controls();
    win::register_class("NotepadEXPluginMain", npp_proc);
    win::register_class(win::SCI_CLASS, sci_proc);
    let npp = win::window("NotepadEXPluginMain", WS_POPUP | WS_CLIPCHILDREN, main);
    let sci = [0, 1].map(|view| win::sci_window(npp, view));
    plugin(|p| {
        p.dll = dll;
        p.npp = npp;
        p.sci = sci;
    });
    win::hook_dialog_keys();
    let control = message_window("NotepadEXPlugin", Some(control_proc));
    CONTROL.with(|c| c.set(control));
    let hello = Writer::default().text(pass);
    send(ask_at, control, kind::HELLO, 0, &hello.0, None);
    // SAFETY: the message loop of this thread.
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        loop {
            if PeekMessageW(&raw mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                // here, as a fault in the plugin must not pass through a
                // window procedure
                if m.hwnd == control && m.message == TASKS {
                    work();
                } else if m.hwnd == control && paints(m.message) {
                    paint_views(m.message == WM_TIMER);
                // a plugin has no business ending Notepad++ this way
                } else if m.message != WM_QUIT {
                    TranslateMessage(&raw const m);
                    DispatchMessageW(&raw const m);
                }
            } else {
                MsgWaitForMultipleObjectsEx(
                    0,
                    std::ptr::null(),
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }
    }
}

// ----- what NotepadEX wants done --------------------------------------------------

unsafe extern "system" fn control_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // while the plugin runs a dialog
    if msg == TASKS {
        work();
        return 0;
    }
    if paints(msg) {
        paint_views(msg == WM_TIMER);
        return 0;
    }
    if msg != WM_COPYDATA {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let Some((kind, id, bytes)) = received(l).filter(|_| w as HWND == ASK_AT.with(|a| a.get()))
    else {
        return 0;
    };
    match kind {
        kind::ANSWER => {
            ANSWERS.with(|a| a.borrow_mut().insert(id, bytes));
        }
        // The plugin waits for an answer of NotepadEX, which wants this done
        // before it gives that. It goes on listening meanwhile.
        kind::TASKS => {
            WAITING.with(|c| c.borrow_mut().extend(late::unpack(&bytes)));
            ReplyMessage(1);
            work();
        }
        _ => return 0,
    }
    1
}

/// Does all that NotepadEX wants done, and fetches more until there is none.
/// Also inside a task, when the plugin shows a dialog in it or has NotepadEX
/// do something: then the rest is done there, in its order.
fn work() {
    loop {
        while let Some(t) = WAITING.with(|c| c.borrow_mut().pop_front()) {
            done(t.kind, t.id, &t.bytes);
        }
        let (n, tasks) = question(kind::FETCH, &[]);
        if n <= 0 {
            return;
        }
        WAITING.with(|c| c.borrow_mut().extend(late::unpack(&tasks)));
    }
}

/// Does what NotepadEX asked for, and tells it so if it waits for that.
fn done(kind: usize, id: usize, bytes: &[u8]) {
    DEPTH.with(|d| d.set(d.get() + 1));
    let result = execute(kind, &mut Reader(bytes)).unwrap_or_default();
    // NotepadEX knows the plugin once it is loaded
    let known = !matches!(kind, kind::LOAD | kind::QUIT);
    if known && !TOLD.with(|t| t.get()) && takes_over() {
        TOLD.with(|t| t.set(true));
        ask(Writer::default().number(asks::NEEDS_INSIDE).text(""));
    }
    DEPTH.with(|d| d.set(d.get() - 1));
    if id != 0 {
        let (to, from) = (ASK_AT.with(|a| a.get()), CONTROL.with(|c| c.get()));
        send(to, from, kind::DONE, id, &result, None);
    }
    if kind == kind::QUIT {
        std::process::exit(0);
    }
    // it may have painted something, or something else than before
    if kind == kind::COMMAND {
        ink_window::try_again();
        paint_later(SOON, true);
    } else if ink_window::is_awake() {
        paint_later(SOON, false);
    }
}

// ----- what the plugin paints on the text -------------------------------------------

/// The timer of [`paint_later`], of the window that takes calls.
const LATER: usize = 1;
const SOON: u32 = 30;
/// The longest time between two tries to paint what does not change.
const LATEST: u32 = 1000;

thread_local! {
    /// The plugin is painting.
    static PAINTING: Cell<bool> = const { Cell::new(false) };
    /// The next time it is told to paint. Otherwise what it painted by
    /// itself is taken.
    static WHOLE: Cell<bool> = const { Cell::new(false) };
    /// How long to wait after it had its window painted again by itself.
    static WAIT: Cell<u32> = const { Cell::new(SOON) };
}

fn paints(msg: u32) -> bool {
    msg == PAINT || msg == WM_TIMER
}

/// Paints in `ms`, or sooner if that was wanted already.
fn paint_later(ms: u32, whole: bool) {
    let control = CONTROL.with(|c| c.get());
    WHOLE.with(|w| w.set(w.get() || whole));
    // SAFETY: a timer of this thread's window; setting it again moves it.
    unsafe { SetTimer(control, LATER, ms, None) };
}

/// Has the plugin paint on the views and tells NotepadEX what it painted.
/// `timer`: this was put off, and nothing may have changed.
fn paint_views(timer: bool) {
    let whole = !timer || WHOLE.with(|w| w.get());
    if PAINTING.with(|p| p.replace(true)) {
        // it shows a dialog while it paints
        return paint_later(LATEST, whole);
    }
    if whole || timer {
        // SAFETY: as in `paint_later`.
        unsafe { KillTimer(CONTROL.with(|c| c.get()), LATER) };
        WHOLE.with(|w| w.set(false));
    }
    let (sci, npp) = plugin(|p| (p.sci, p.npp));
    let apart = Some(npp);
    let to = ink_window::Windows { sci, apart };
    let wait = WAIT.with(|w| w.get());
    let slower = || WAIT.with(|w| w.set((wait * 2).min(LATEST)));
    let mut again = None;
    let question = if whole {
        let (known, out) = ask(Writer::default().number(asks::VIEWS));
        let views = ink::read_views(&out).filter(|_| known != 0);
        views.map(|views| {
            let f = plugin(|p| p.loaded.as_ref().map(|l| l.be_notified));
            let mut painted = |view: usize| {
                let mut n = ScNotification::new(sci[view], 0, SCN_PAINTED);
                if let Some(f) = f {
                    // SAFETY: the plugin's beNotified.
                    unsafe { f(&raw mut n) };
                }
            };
            // SAFETY: the windows of this process.
            let done = unsafe { ink_window::cycle(&to, views, &mut painted) };
            again = done.again;
            if done.changed || !timer {
                WAIT.with(|w| w.set(SOON));
            } else {
                slower();
            }
            Some(done.message)
        })
    } else {
        let (message, changed) = ink_window::take(&to);
        Some(changed.then_some(message))
    };
    let told = match question {
        Some(Some(message)) => {
            let mut q = Writer::default().number(asks::INK);
            q.0.extend_from_slice(&message.0);
            ask(q).0 != 0
        }
        // nothing new
        Some(None) => true,
        // NotepadEX cannot answer now
        None => false,
    };
    PAINTING.with(|p| p.set(false));
    if !told {
        ink_window::send_anew();
        slower();
        paint_later(wait, true);
    } else if let Some(d) = again {
        paint_later(d.as_millis() as u32 + 1, true);
    }
}

/// Whether the plugin reads the messages of the main window, or shows a
/// window of its own in it: the windows here only stand in for the real
/// ones, so neither does anything.
fn takes_over() -> bool {
    let (npp, known) = plugin(|p| {
        let docked = p.docked.iter().map(|d| d.client);
        let known: Vec<HWND> = p.sci.iter().copied().chain(docked).collect();
        (p.npp, known)
    });
    // SAFETY: windows of this thread.
    unsafe {
        if GetWindowLongPtrW(npp, GWLP_WNDPROC) != npp_proc as *const () as isize {
            return true;
        }
        let mut w = GetWindow(npp, GW_CHILD);
        while !w.is_null() {
            let shown = GetWindowLongPtrW(w, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            if shown && !known.contains(&w) {
                return true;
            }
            w = GetWindow(w, GW_HWNDNEXT);
        }
    }
    false
}

fn execute(kind: usize, r: &mut Reader) -> Option<Vec<u8>> {
    match kind {
        kind::LOAD => {
            let (data, dll) = plugin(|p| {
                let data = NppData {
                    npp: p.npp,
                    sci_main: p.sci[0],
                    sci_second: p.sci[1],
                };
                (data, p.dll.clone())
            });
            let loaded = match Loaded::new(data, &dll) {
                Ok(l) => l,
                Err(e) => return Some(Writer::default().number(0).text(&e).0),
            };
            let items = loaded.items();
            let mut w = Writer::default()
                .number(1)
                .text(&loaded.name)
                .number(items.len() as isize);
            for i in items {
                let key = i.shortcut.map_or(-1, |k| {
                    isize::from(k.key)
                        | isize::from(k.ctrl) << 8
                        | isize::from(k.alt) << 9
                        | isize::from(k.shift) << 10
                });
                w = w
                    .text(&i.name)
                    .number(i.command as isize)
                    .number(i.checked as isize)
                    .number(key);
            }
            plugin(|p| p.loaded = Some(loaded));
            return Some(w.0);
        }
        kind::IDS => plugin(|p| {
            let first = r.number()?;
            p.loaded.as_mut()?.set_ids(first as i32);
            Some(())
        })?,
        kind::NOTIFY => {
            let from = r.number()?;
            let raw = r.bytes()?;
            let has_text = r.number()? != 0;
            let text = [r.bytes()?, &[0]].concat();
            if raw.len() != std::mem::size_of::<ScNotification>() {
                return None;
            }
            // SAFETY: the bytes of such a structure, from the same program;
            // its pointers are replaced.
            let mut n = unsafe { raw.as_ptr().cast::<ScNotification>().read_unaligned() };
            let message = wide(&String::from_utf8_lossy(&text[..text.len() - 1]));
            n.nmhdr.hwnd_from = plugin(|p| match from {
                0 => p.npp,
                v => p.sci[(v as usize - 1).min(1)],
            });
            n.text = if has_text {
                text.as_ptr()
            } else {
                std::ptr::null()
            };
            if from == 0 && n.nmhdr.code == NPPN_CMDLINEPLUGINMSG {
                n.nmhdr.id_from = message.as_ptr() as usize;
            }
            let f = plugin(|p| p.loaded.as_ref().map(|l| l.be_notified))?;
            let typed = from != 0 && n.nmhdr.code == SCN_CHARADDED;
            let before = TYPED.with(|t| t.replace(typed));
            // SAFETY: the plugin's beNotified; what is pointed at lives for
            // the call.
            unsafe { f(&raw mut n) };
            TYPED.with(|t| t.set(before));
        }
        kind::MESSAGE => {
            let (msg, w, l) = (r.number()?, r.number()?, r.number()?);
            let f = plugin(|p| p.loaded.as_ref().map(|l| l.message_proc))?;
            // SAFETY: the plugin's messageProc, with numbers only.
            let result = unsafe { f(msg as u32, w as usize, l) };
            return Some(Writer::default().number(result).0);
        }
        kind::COMMAND => {
            let entry = usize::try_from(r.number()?).ok()?;
            let f = plugin(|p| p.loaded.as_ref().and_then(|l| l.command(entry)))?;
            // SAFETY: the plugin's command.
            unsafe { f() };
        }
        kind::DOCKED => {
            let (client, code) = (r.number()? as HWND, r.number()? as u32);
            let npp = plugin(|p| p.npp);
            // SAFETY: a panel of the plugin.
            unsafe { super::place::tell_here(npp, client, code) };
        }
        kind::PLACE => {
            let windows = plugin(|p| [p.npp, p.sci[0], p.sci[1]]);
            for w in windows {
                let Some(x) = r.number() else { break };
                let [y, width, height] = [r.number()?, r.number()?, r.number()?];
                let [x, y, width, height] = [x, y, width, height].map(|n| n as i32);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                // SAFETY: a window of this process.
                unsafe { SetWindowPos(w, std::ptr::null_mut(), x, y, width, height, flags) };
            }
        }
        kind::FIT => {
            // SAFETY: a panel of the plugin, or a window that is gone.
            unsafe { super::place::fit_here(r.number()? as HWND) };
        }
        _ => {}
    }
    Some(Vec::new())
}

// ----- questions to NotepadEX -------------------------------------------------------

/// Asks NotepadEX, and waits for the answer: what the message gives, and
/// bytes. NotepadEX may have the plugin do something meanwhile.
///
/// What the plugin is told late can meet NotepadEX in the middle of a frame,
/// where it has no answer: a length of 0, say, would be a wrong one. It is
/// asked again then, unless NotepadEX itself waits for the plugin.
fn ask(question: Writer) -> (isize, Vec<u8>) {
    let late = DEPTH.with(|d| d.get()) > 0 || PAINTING.with(|p| p.get());
    if !late || is_awaited() {
        return self::question(kind::ASK, &question.0);
    }
    let mut pause = 1;
    loop {
        let answer = self::question(kind::ASK_PATIENTLY, &question.0);
        if answer.0 != BUSY {
            return answer;
        }
        // SAFETY: only messages that were sent are looked at.
        unsafe {
            let none = std::ptr::null();
            MsgWaitForMultipleObjectsEx(0, none, pause, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
            let mut m: MSG = std::mem::zeroed();
            let sent = PM_NOREMOVE | QS_SENDMESSAGE << 16;
            PeekMessageW(&raw mut m, std::ptr::null_mut(), 0, 0, sent);
        }
        pause = (pause * 2).min(32);
    }
}

/// Whether another process waits until this one has dealt with a message:
/// NotepadEX moves a panel that the plugin just gave it, say.
fn is_awaited() -> bool {
    // SAFETY: only looks at the message that is being dealt with.
    let how = unsafe { InSendMessageEx(std::ptr::null()) };
    how & (ISMEX_SEND | ISMEX_REPLIED) == ISMEX_SEND
}

/// Sends NotepadEX something and waits for the answer.
fn question(kind: usize, bytes: &[u8]) -> (isize, Vec<u8>) {
    let id = NEXT.with(|n| n.replace(n.get() + 1));
    let (to, from) = (ASK_AT.with(|a| a.get()), CONTROL.with(|c| c.get()));
    let r = send(to, from, kind, id, bytes, None).unwrap_or(0);
    let out = ANSWERS.with(|a| a.borrow_mut().remove(&id));
    (r, out.unwrap_or_default())
}

/// The window procedure of what the plugin takes for Notepad++.
unsafe extern "system" fn npp_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let main = MAIN.with(|m| m.get());
    match msg {
        _ if win::is_npp_message(msg) => nppm(msg, w, l),
        WM_COMMAND if l == 0 && (w >> 16) & 0xFFFF <= 1 => {
            let id = (w & 0xFFFF) as isize;
            ask(Writer::default().number(asks::COMMAND).number(id)).0
        }
        // a dialog of the plugin that has to be answered first
        WM_ENABLE => {
            EnableWindow(main, w as i32);
            0
        }
        WM_SETFOCUS => {
            SetForegroundWindow(main);
            0
        }
        WM_CLOSE => {
            PostMessageW(main, WM_CLOSE, 0, 0);
            0
        }
        _ => {
            stay_hidden(msg, w, l);
            DefWindowProcW(hwnd, msg, w, l)
        }
    }
}

/// These windows only stand in for the real ones.
unsafe fn stay_hidden(msg: u32, w: WPARAM, l: LPARAM) {
    // but for the time a plugin paints on them, when nobody sees them
    if ink_window::is_showing() {
        return;
    }
    if msg == WM_WINDOWPOSCHANGING {
        if let Some(pos) = (l as *mut WINDOWPOS).as_mut() {
            pos.flags &= !SWP_SHOWWINDOW;
        }
    } else if msg == WM_STYLECHANGING && w as i32 == GWL_STYLE {
        if let Some(st) = (l as *mut STYLESTRUCT).as_mut() {
            st.styleNew &= !WS_VISIBLE;
        }
    }
}

/// An `NPPM_*` message of the plugin.
unsafe fn nppm(msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        NPPM_MODELESSDIALOG => {
            win::dialog_keys_for(l as HWND, w as u32 == MODELESSDIALOGADD);
            l
        }
        NPPM_DMMREGASDCKDLG => {
            let Some(d) = (l as *const DockData).as_ref() else {
                return 0;
            };
            win::dialog_keys_for(d.client, true);
            plugin(|p| {
                p.docked.retain(|x| x.client != d.client);
                p.docked.push(*d);
            });
            dock(d)
        }
        // what the caption says is read again where the plugin keeps it
        NPPM_DMMUPDATEDISPINFO => {
            let known = plugin(|p| p.docked.iter().find(|d| d.client == l as HWND).copied());
            known.map_or(0, |d| dock(&d))
        }
        NPPM_ADDTOOLBARICON_DEPRECATED | NPPM_ADDTOOLBARICON_FORDARKMODE => {
            let icons = l as *const *mut std::ffi::c_void;
            if icons.is_null() {
                return 0;
            }
            let light = win::image_of(*icons.add(1), true).or_else(|| win::image_of(*icons, false));
            let dark = (msg == NPPM_ADDTOOLBARICON_FORDARKMODE)
                .then(|| win::image_of(*icons.add(2), true))
                .flatten();
            let mut q = Writer::default().number(asks::TOOLBAR).number(w as isize);
            for i in [light, dark] {
                let (size, pixels) = i.map_or(([0, 0], Vec::new()), |i| {
                    let px = i.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied());
                    (i.resolution(), px.collect())
                });
                q = q.number(size[0] as isize).number(size[1] as isize);
                q = q.bytes(&pixels);
            }
            ask(q).0
        }
        NPPM_CREATESCINTILLAHANDLE => {
            let parent = match l as HWND {
                h if h.is_null() => plugin(|p| p.npp),
                h => h,
            };
            win::window(win::SCI_CLASS, WS_CHILD | WS_CLIPSIBLINGS, parent) as isize
        }
        NPPM_GETOPENFILENAMES_DEPRECATED
        | NPPM_GETOPENFILENAMESPRIMARY_DEPRECATED
        | NPPM_GETOPENFILENAMESSECOND_DEPRECATED => {
            let views = match msg {
                NPPM_GETOPENFILENAMESPRIMARY_DEPRECATED => 0..1,
                NPPM_GETOPENFILENAMESSECOND_DEPRECATED => 1..2,
                _ => 0..2,
            };
            let names = w as *const isize;
            if names.is_null() {
                return 0;
            }
            let mut n = 0;
            for view in views {
                let count = nppm(NPPM_GETNBOPENFILES, 0, view + PRIMARY_VIEW as isize);
                for i in 0..count.min(l - n) {
                    let id = nppm(NPPM_GETBUFFERIDFROMPOS, i as usize, view);
                    let to = *names.add(n as usize);
                    nppm(NPPM_GETFULLPATHFROMBUFFERID, id as usize, to);
                    n += 1;
                }
            }
            n
        }
        NPPM_GETNBSESSIONFILES | NPPM_GETSESSIONFILES => {
            let q = Writer::default().number(asks::SESSION_FILES);
            let (known, out) = ask(q.text(&from_wide(l as *const u16)));
            let mut r = Reader(&out);
            let files: Vec<String> = std::iter::from_fn(|| r.text()).collect();
            if msg == NPPM_GETNBSESSIONFILES {
                if let Some(p) = (w as *mut i32).as_mut() {
                    *p = known as i32;
                }
                return files.len() as isize;
            }
            let names = w as *const isize;
            if known == 0 || names.is_null() {
                return 0;
            }
            for (n, f) in files.iter().enumerate() {
                to_wide(*names.add(n), 0, f);
            }
            1
        }
        NPPM_SAVESESSION => {
            let Some(s) = (l as *const win::SessionInfo).as_ref() else {
                return 0;
            };
            let mut q = Writer::default()
                .number(asks::SAVE_SESSION)
                .text(&from_wide(s.path));
            if !s.files.is_null() {
                for n in 0..s.nb_file.max(0) as usize {
                    q = q.text(&from_wide(*s.files.add(n)));
                }
            }
            match ask(q).0 {
                0 => 0,
                _ => s.path as isize,
            }
        }
        // what it points at means nothing to a plugin in another process
        NPPM_MSGTOPLUGIN => {
            let module = from_wide(w as *const u16);
            let own = plugin(|p| {
                let name = p.dll.file_name()?.to_string_lossy();
                let own = name.eq_ignore_ascii_case(&module);
                own.then(|| p.loaded.as_ref().map(|l| l.message_proc))?
            });
            if let Some(f) = own {
                f(msg, w, l);
                return 1;
            }
            ask(Writer::default().number(asks::NEEDS_INSIDE).text(&module)).0
        }
        _ => {
            let none = &mut |_: Param, _: usize| 0;
            let Some(packed) = wire::pack(false, msg, w, l, none) else {
                return 0;
            };
            let q = Writer::default().number(asks::NPP).number(msg as isize);
            let (r, out) = ask(q.bytes(&packed));
            wire::unpack(false, msg, l, &out);
            // the path that was given, not NotepadEX's copy of it
            if msg == NPPM_SAVECURRENTSESSION && r != 0 {
                return l;
            }
            r
        }
    }
}

/// Tells NotepadEX of a panel, or what its caption says now.
///
/// # Safety
/// What the panel was registered with is still there, as Notepad++ expects.
unsafe fn dock(d: &DockData) -> LRESULT {
    let q = Writer::default()
        .number(asks::DOCK)
        .number(d.client as isize)
        .number(d.dlg_id as isize)
        .number(d.mask as isize)
        .text(&from_wide(d.name))
        .text(&from_wide(d.module_name))
        .text(&if d.mask & win::DWS_ADDINFO != 0 {
            from_wide(d.add_info)
        } else {
            String::new()
        });
    ask(q).0
}

/// The view of a Scintilla window. One that the plugin made gets a view of
/// its own when it is first used.
fn view_of(hwnd: HWND) -> Option<usize> {
    own_window::view_of(hwnd).or_else(|| {
        let q = Writer::default().number(asks::NEW_VIEW);
        // 0: NotepadEX cannot answer now
        let view = ask(q.number(hwnd as isize)).0 as usize;
        if view < own::FIRST {
            return None;
        }
        own_window::set_view(hwnd, view);
        Some(view)
    })
}

/// A question about what a window of the plugin's own shows.
fn ask_own(question: Writer) -> Option<Vec<u8>> {
    let mut q = Writer::default().number(asks::OWN);
    q.0.extend_from_slice(&question.0);
    let (known, out) = ask(q);
    (known != 0).then_some(out)
}

/// The window procedure of a Scintilla window.
unsafe extern "system" fn sci_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let editor = own_window::is_editor(hwnd);
    match msg {
        SCI_GETDIRECTFUNCTION => direct as *const () as isize,
        SCI_GETDIRECTSTATUSFUNCTION => direct_status as *const () as isize,
        SCI_GETDIRECTPOINTER => hwnd as isize,
        2000..=4999 => view_of(hwnd).map_or(0, |view| sci(view, msg, w, l)),
        WM_NCDESTROY => {
            own_window::forget(hwnd);
            DefWindowProcW(hwnd, msg, w, l)
        }
        _ if !editor => own_window::window(hwnd, msg, w, l, view_of, ask_own)
            .unwrap_or_else(|| DefWindowProcW(hwnd, msg, w, l)),
        WM_SETFOCUS => {
            sci(own_window::view_of(hwnd).unwrap_or(0), SCI_GRABFOCUS, 0, 0);
            SetForegroundWindow(MAIN.with(|m| m.get()));
            0
        }
        // Windows, or the plugin, wants it painted. What the plugin paints
        // on it comes after this.
        WM_PAINT => {
            ink_window::paint(hwnd);
            if !PAINTING.with(|p| p.get()) {
                paint_later(WAIT.with(|w| w.get()), true);
            }
            0
        }
        WM_ERASEBKGND => 1,
        _ => {
            stay_hidden(msg, w, l);
            DefWindowProcW(hwnd, msg, w, l)
        }
    }
}

/// An `SCI_*` message of the plugin.
unsafe fn sci(view: usize, msg: u32, w: usize, l: isize) -> isize {
    if matches!(msg, SCI_GETCHARACTERPOINTER | SCI_GETRANGEPOINTER) {
        return text(view, if msg == SCI_GETRANGEPOINTER { w } else { 0 });
    }
    // its memory is read here, where the plugin is
    if has_old_range(msg, l, || sci(view, SCI_GETLENGTH, 0, 0) as usize) {
        return widen_range(msg, l, |msg, l| sci(view, msg, w, l));
    }
    let mut picture = plugin(|p| {
        let picture = p.pictures.entry(view).or_default();
        picture.see(msg, w);
        *picture
    });
    picture.see(msg, w);
    let size = &mut |p: Param, w: usize| match p {
        Param::Pixels => picture.bytes(),
        // a style for each byte of the text; only this message reads them
        _ if msg == SCI_ANNOTATIONSETSTYLES => sci(view, SCI_ANNOTATIONGETTEXT, w, 0) as usize,
        _ => 0,
    };
    let Some(packed) = wire::pack(true, msg, w, l, size) else {
        return 0;
    };
    let q = Writer::default()
        .number(asks::SCI)
        .number(view as isize)
        .number(msg as isize);
    let typed = TYPED.with(|t| t.get()) as isize;
    let (r, out) = ask(q.bytes(&packed).number(typed));
    wire::unpack(true, msg, l, &out);
    r
}

/// The address of byte `at` of the view's text, in this process. It holds
/// until the plugin asks again after a change, as Scintilla's does.
fn text(view: usize, at: usize) -> isize {
    let of = plugin(|p| p.texts.get(&view).map_or((0, 0), |t| t.of));
    let q = Writer::default()
        .number(asks::TEXT)
        .number(view as isize)
        .number(of.0)
        .number(of.1);
    let (_, out) = ask(q);
    plugin(|p| {
        let t = p.texts.entry(view).or_default();
        let mut r = Reader(&out);
        if let (Some(doc), Some(revision), Some(bytes)) = (r.number(), r.number(), r.bytes()) {
            t.of = (doc, revision);
            t.bytes = [bytes, &[0]].concat();
        }
        if t.bytes.is_empty() {
            t.bytes.push(0);
        }
        // inside the text, or on its NUL
        &raw const t.bytes[at.min(t.bytes.len() - 1)] as isize
    })
}

/// `SCI_GETDIRECTFUNCTION`; `window` is what `SCI_GETDIRECTPOINTER` gave.
unsafe extern "C" fn direct(window: isize, msg: u32, w: usize, l: isize) -> isize {
    if THREAD.load(std::sync::atomic::Ordering::Relaxed) == GetCurrentThreadId() {
        return sci_proc(window as HWND, msg, w, l);
    }
    // only the thread of the windows can ask
    SendMessageW(window as HWND, msg, w, l)
}

unsafe extern "C" fn direct_status(
    window: isize,
    msg: u32,
    w: usize,
    l: isize,
    status: *mut i32,
) -> isize {
    let r = direct(window, msg, w, l);
    if !status.is_null() {
        *status = 0;
    }
    r
}
