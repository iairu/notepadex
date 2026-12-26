//! A fenced program in a terminal. A console belongs to the user who made
//! it, so the program gets one of its own, in the account, and the two
//! starters pass on what is typed and what is written, as ssh does.
//!
//! What goes to the program is in parts, each a letter, a length and that
//! many bytes: `t` for what is typed, `s` for a new size.

use super::{check, failed, wait, Handle};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::Threading::*;

/// Columns and rows.
type Size = (i16, i16);

fn utf8() {
    // SAFETY: plain calls.
    unsafe {
        SetConsoleCP(65001);
        SetConsoleOutputCP(65001);
    }
}

/// The size of the console that `output` writes to.
fn console_size(output: HANDLE) -> Option<Size> {
    // SAFETY: a structure of numbers, which the call fills in.
    unsafe {
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        if GetConsoleScreenBufferInfo(output, &mut info) == 0 {
            return None;
        }
        let w = info.srWindow;
        Some(((w.Right - w.Left + 1).max(1), (w.Bottom - w.Top + 1).max(1)))
    }
}

pub fn given_size(v: &Value) -> Option<Size> {
    let n = |i: usize| i16::try_from(v[i].as_i64()?).ok().filter(|n| *n > 0);
    Some((n(0)?, n(1)?))
}

fn send(to: &Mutex<PipeWriter>, kind: u8, bytes: &[u8]) -> std::io::Result<()> {
    let mut to = to.lock().unwrap_or_else(|e| e.into_inner());
    let mut part = vec![kind];
    part.extend((bytes.len() as u32).to_le_bytes());
    part.extend(bytes);
    to.write_all(&part)
}

/// The next part, `None` at the end.
fn receive(from: &mut impl Read) -> Option<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    from.read_exact(&mut head).ok()?;
    let n = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
    let mut bytes = vec![0; n as usize];
    from.read_exact(&mut bytes).ok()?;
    Some((head[0], bytes))
}

/// The user's side: between the console and the pipes.
pub struct Outer {
    size: Size,
    to: PipeWriter,
    from: PipeReader,
    /// The program's ends.
    theirs: (PipeReader, PipeWriter),
}

impl Outer {
    /// `None` when this process has no console on both sides.
    pub fn new() -> Result<Option<Outer>, String> {
        // SAFETY: plain calls; a handle that is none is refused.
        let size = unsafe {
            let (input, output) = (
                GetStdHandle(STD_INPUT_HANDLE),
                GetStdHandle(STD_OUTPUT_HANDLE),
            );
            let mut mode = 0;
            if GetConsoleMode(input, &mut mode) == 0 {
                return Ok(None);
            }
            let Some(size) = console_size(output) else {
                return Ok(None);
            };
            // keys as they are, for the other console to understand
            check(
                SetConsoleMode(input, ENABLE_VIRTUAL_TERMINAL_INPUT),
                "the terminal does not take keys as they are",
            )?;
            let raw = ENABLE_PROCESSED_OUTPUT
                | ENABLE_VIRTUAL_TERMINAL_PROCESSING
                | DISABLE_NEWLINE_AUTO_RETURN;
            check(SetConsoleMode(output, raw), "no terminal")?;
            size
        };
        utf8();
        let (theirs_in, to) = std::io::pipe().map_err(|e| e.to_string())?;
        let (from, theirs_out) = std::io::pipe().map_err(|e| e.to_string())?;
        Ok(Some(Outer {
            size,
            to,
            from,
            theirs: (theirs_in, theirs_out),
        }))
    }

    pub fn size(&self) -> Value {
        json!([self.size.0, self.size.1])
    }

    pub fn handles(&self) -> [HANDLE; 3] {
        let out = self.theirs.1.as_raw_handle();
        [self.theirs.0.as_raw_handle(), out, out]
    }

    /// Passes everything on, until the program's side closes: the thread
    /// that does ends then.
    pub fn start(self) -> JoinHandle<()> {
        let Outer {
            mut size,
            to,
            mut from,
            theirs,
        } = self;
        // or the pipes never close
        drop(theirs);
        let to = Arc::new(Mutex::new(to));
        let keys = to.clone();
        std::thread::spawn(move || {
            // SAFETY: this process's own handle, open as long as it runs.
            let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
            let mut buffer = [0u16; 4096];
            // half of a letter outside of the first 65,536
            let mut half = None;
            loop {
                let mut n = 0;
                // SAFETY: the buffer has the size told.
                let ok = unsafe {
                    let at = buffer.as_mut_ptr().cast();
                    ReadConsoleW(input, at, buffer.len() as u32, &mut n, null())
                };
                if ok == 0 {
                    return;
                }
                let mut typed: Vec<u16> = half.take().into_iter().collect();
                typed.extend(&buffer[..n as usize]);
                if typed.last().is_some_and(|c| (0xd800..0xdc00).contains(c)) {
                    half = typed.pop();
                }
                let text = String::from_utf16_lossy(&typed);
                if !text.is_empty() && send(&keys, b't', text.as_bytes()).is_err() {
                    return;
                }
            }
        });
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(150));
            // SAFETY: as above.
            let now = console_size(unsafe { GetStdHandle(STD_OUTPUT_HANDLE) });
            if let Some(now) = now.filter(|n| *n != size) {
                size = now;
                let [a, b] = now.0.to_le_bytes();
                let [c, d] = now.1.to_le_bytes();
                if send(&to, b's', &[a, b, c, d]).is_err() {
                    return;
                }
            }
        });
        std::thread::spawn(move || {
            // SAFETY: the handle stays this process's own: the file is
            // never closed.
            let screen = unsafe { File::from_raw_handle(GetStdHandle(STD_OUTPUT_HANDLE)) };
            let mut screen = std::mem::ManuallyDrop::new(screen);
            let mut buffer = [0; 16 * 1024];
            while let Ok(n) = from.read(&mut buffer) {
                if n == 0 || screen.write_all(&buffer[..n]).is_err() {
                    return;
                }
            }
        })
    }
}

/// A console without a window.
struct Console(HPCON);

// SAFETY: its calls may come from any thread.
unsafe impl Send for Console {}

impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: this console's own, closed only here.
        unsafe { ClosePseudoConsole(self.0) };
    }
}

fn coord((x, y): Size) -> COORD {
    COORD { X: x, Y: y }
}

/// In the account: runs the program in a console of its own.
pub fn run(
    size: Size,
    token: &Handle,
    exe: &[u16],
    line: &mut [u16],
    folder: Option<&[u16]>,
) -> Result<u32, String> {
    let (their_in, mut typed) = std::io::pipe().map_err(|e| e.to_string())?;
    let (mut written, their_out) = std::io::pipe().map_err(|e| e.to_string())?;
    // SAFETY: the structures are zeroed as documented, every pointer lives
    // through its call, and the list of attributes has the size asked for.
    let (console, process) = unsafe {
        let mut console: HPCON = std::mem::zeroed();
        let r = CreatePseudoConsole(
            coord(size),
            their_in.as_raw_handle(),
            their_out.as_raw_handle(),
            0,
            &mut console,
        );
        if r < 0 {
            return Err(format!("no console for it (0x{r:08x})"));
        }
        let console = Console(console);
        let mut bytes = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        let mut list = vec![0u64; bytes.div_ceil(8)];
        let list: LPPROC_THREAD_ATTRIBUTE_LIST = list.as_mut_ptr().cast();
        check(
            InitializeProcThreadAttributeList(list, 1, 0, &mut bytes),
            "no list of attributes",
        )?;
        check(
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console.0 as *const _,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ),
            "no console for it",
        )?;
        let mut startup: STARTUPINFOEXW = std::mem::zeroed();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // not this process's pipes, but the console
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
        startup.lpAttributeList = list;
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessAsUserW(
            token.0,
            exe.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
            null(),
            folder.map_or(null(), |f| f.as_ptr()),
            &raw const startup.StartupInfo,
            &mut process,
        );
        let result = check(ok, "it does not start");
        DeleteProcThreadAttributeList(list);
        result?;
        (console, process)
    };
    drop((their_in, their_out));
    let console = Arc::new(Mutex::new(Some(console)));
    let sized = console.clone();
    let own = |n| -> Result<File, String> {
        // SAFETY: this process's own pipe, which nothing else here uses.
        let h = unsafe { GetStdHandle(n) };
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return Err(failed("no pipe"));
        }
        // SAFETY: as above; it is closed once, by the file.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) }.into())
    };
    let (mut keys, mut screen) = (own(STD_INPUT_HANDLE)?, own(STD_OUTPUT_HANDLE)?);
    std::thread::spawn(move || {
        while let Some((kind, bytes)) = receive(&mut keys) {
            if kind == b't' {
                let _ = typed.write_all(&bytes);
            } else if let [a, b, c, d] = bytes[..] {
                let size = (i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d]));
                if let Some(c) = &*sized.lock().unwrap_or_else(|e| e.into_inner()) {
                    // SAFETY: the console is open while it is held here.
                    unsafe { ResizePseudoConsole(c.0, coord(size)) };
                }
            }
        }
    });
    let out = std::thread::spawn(move || {
        let mut buffer = [0; 16 * 1024];
        while let Ok(n) = written.read(&mut buffer) {
            if n == 0 || screen.write_all(&buffer[..n]).is_err() {
                return;
            }
        }
    });
    let code = wait(process);
    // the last of what it wrote comes as the console closes
    drop(console.lock().unwrap_or_else(|e| e.into_inner()).take());
    let _ = out.join();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_arrive_whole() {
        let (mut from, to) = std::io::pipe().unwrap();
        let to = Mutex::new(to);
        send(&to, b't', "ž".as_bytes()).unwrap();
        send(&to, b's', &[1, 0, 2, 0]).unwrap();
        drop(to);
        assert_eq!(receive(&mut from), Some((b't', "ž".as_bytes().to_vec())));
        assert_eq!(receive(&mut from), Some((b's', vec![1, 0, 2, 0])));
        assert_eq!(receive(&mut from), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(given_size(&json!([80, 24])), Some((80, 24)));
        assert_eq!(given_size(&Value::Null), None);
        assert_eq!(given_size(&json!([0, 24])), None);
    }
}
