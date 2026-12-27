//! NotepadEX's own program, started again to decode with the system's
//! decoders: both ends of its pipe.
//!
//! It says [`YES`] and the size of the pictures, then for each its time and
//! its pixels; or [`NO`] and why.

use crate::{piece, Frame, Job, Running, Shared, RATE};
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

const ARGUMENT: &str = "--decode-video";
/// The argument of a process that is not shut in.
#[cfg(windows)]
const OPEN: &str = "open";
const YES: u8 = 1;
const NO: u8 = 0;
/// Larger pictures are not taken.
const MOST: u32 = 8192;

// ----- the process that decodes ------------------------------------------------

/// Decodes a video, when this process was started for that. Before anything
/// else in `main`.
pub fn run_if_asked() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != ARGUMENT {
        return None;
    }
    let mut number = || args.next()?.to_str()?.parse::<f64>().ok();
    let (from, w, h) = (number()?, number()? as u32, number()? as u32);
    #[cfg(windows)]
    match args.next() {
        Some(a) if a == OPEN => {}
        _ if nex_cell::shut(nex_cell::MEMORY).is_err() => return Some(1),
        _ => {}
    }
    let mut out = Out {
        to: output(),
        from,
        held: None,
        last: None,
    };
    #[cfg(windows)]
    let done = crate::windows::decode(from, [w, h], &mut out);
    #[cfg(target_os = "macos")]
    let done = match args.next() {
        Some(path) => crate::macos::decode(path.as_ref(), from, [w, h], &mut out),
        None => return Some(1),
    };
    // (after the first picture this is no picture any more: it ends there)
    let done = done.and_then(|()| out.end().map_err(|e| e.to_string()));
    if let Err(e) = done {
        let _ = out.to.write_all(&[NO]);
        let _ = out.to.write_all(e.as_bytes());
        return Some(1);
    }
    Some(0)
}

/// The standard output, without the search for line ends that `Stdout` does.
fn output() -> File {
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        // SAFETY: it is open until the process ends, and nobody else uses it
        unsafe { File::from_raw_handle(io::stdout().as_raw_handle()) }
    }
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        // SAFETY: as above
        unsafe { File::from_raw_fd(1) }
    }
}

/// Where the pictures go. The first is the one that shows at `from`, and
/// those that come too soon after another are left out.
pub struct Out {
    to: File,
    from: f64,
    held: Option<(f64, Vec<u8>)>,
    last: Option<f64>,
}

impl Out {
    /// Says how large the pictures are, once, before the first.
    pub fn size(&mut self, [w, h]: [u32; 2]) -> io::Result<()> {
        let mut head = vec![YES];
        head.extend(w.to_le_bytes());
        head.extend(h.to_le_bytes());
        self.to.write_all(&head)
    }

    /// `at`: in seconds. `rgba` is asked for the pixels if they are wanted.
    pub fn frame(&mut self, at: f64, rgba: impl FnOnce() -> Vec<u8>) -> io::Result<()> {
        if self.last.is_none() && at <= self.from {
            self.held = Some((at, rgba()));
            return Ok(());
        }
        self.end()?;
        if self.last.is_some_and(|l| at - l < 0.9 / RATE) {
            return Ok(());
        }
        self.write(at, &rgba())
    }

    fn end(&mut self) -> io::Result<()> {
        match self.held.take() {
            Some((at, rgba)) => self.write(at, &rgba),
            None => Ok(()),
        }
    }

    fn write(&mut self, at: f64, rgba: &[u8]) -> io::Result<()> {
        self.last = Some(at);
        self.to.write_all(&at.to_le_bytes())?;
        self.to.write_all(rgba)
    }
}

/// Rows of blue, green, red and a byte of nothing, as RGBA. `stride`: from
/// one row to the next in bytes, less than nothing if the last comes first.
pub fn rgba(rows: &[u8], stride: isize, [w, h]: [u32; 2]) -> Vec<u8> {
    let (w, h) = (w as usize * 4, h as usize);
    let step = stride.unsigned_abs();
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let y = if stride < 0 { h - 1 - y } else { y };
        let row = rows.get(y * step..y * step + w).unwrap_or_default();
        out.extend(
            row.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|[b, g, r, _]| [*r, *g, *b, 255]),
        );
    }
    out.resize(w * h, 255);
    out
}

// ----- the NotepadEX that asks -------------------------------------------------

pub fn read(job: &Job, shared: &Shared, mut to: impl FnMut(Frame) -> bool) -> Result<(), String> {
    let done = attempt(job, shared, true, &mut to);
    // The decoders that come from the Microsoft Store, as that for WebM does,
    // may not be there for a process that is shut in.
    #[cfg(windows)]
    if done
        .as_ref()
        .is_err_and(|e| e == crate::windows::NO_DECODER)
    {
        shared.end();
        return attempt(job, shared, false, &mut to);
    }
    done
}

/// `shut_in`: in a process without files and network, where there is one.
fn attempt(
    job: &Job,
    shared: &Shared,
    shut_in: bool,
    to: &mut impl FnMut(Frame) -> bool,
) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let [w, h] = job.size;
    let args = [
        ARGUMENT.to_string(),
        format!("{:.3}", job.from),
        w.to_string(),
        h.to_string(),
    ];
    #[cfg(windows)]
    let file = File::open(&job.path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let shut = match shut_in {
        true => {
            let args = args.each_ref().map(String::as_str);
            let mut cell = nex_cell::Cell::start_with(&exe, &args, nex_cell::MEMORY, &file)?;
            let from = cell.from().map(std::os::windows::io::OwnedHandle::from);
            Some((Running::Cell(cell), from))
        }
        false => None,
    };
    #[cfg(target_os = "macos")]
    let shut: Option<(Running, Option<std::os::fd::OwnedFd>)> = None;
    let _ = shut_in;
    let (running, from) = match shut {
        Some(s) => s,
        None => {
            let mut command = Command::new(exe);
            command
                .args(args)
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt as _;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                command
                    .arg(OPEN)
                    .stdin(file)
                    .creation_flags(CREATE_NO_WINDOW);
            }
            #[cfg(target_os = "macos")]
            command.arg(&job.path).stdin(Stdio::null());
            let mut child = command.spawn().map_err(|e| e.to_string())?;
            let from = child.stdout.take().map(Into::into);
            (Running::Program(child), from)
        }
    };
    let mut from = File::from(from.ok_or("its process has no output")?);
    if !shared.keep(running) {
        return Ok(());
    }
    // (what comes is not trusted: the file may have taken over the process)
    let mut head = [NO];
    from.read_exact(&mut head)
        .map_err(|_| "the decoder of the system stopped".to_string())?;
    if head != [YES] {
        let mut why = Vec::new();
        let _ = from.take(400).read_to_end(&mut why);
        return Err(String::from_utf8_lossy(&why).into_owned());
    }
    let mut number = || {
        let n = piece(&mut from, 4)?;
        Some(u32::from_le_bytes(n.try_into().ok()?)).filter(|n| (1..=MOST).contains(n))
    };
    let (Some(w), Some(h)) = (number(), number()) else {
        return Err("the decoder of the system gave no size".into());
    };
    let (w, h) = (w as usize, h as usize);
    let mut any = false;
    while let Some(at) = piece(&mut from, 8) {
        let at = f64::from_le_bytes(at.try_into().unwrap_or_default());
        let Some(rgba) = piece(&mut from, w * h * 4).filter(|_| at.is_finite()) else {
            break;
        };
        any = true;
        let size = [w, h];
        // (Media Foundation has turned it already)
        let turns = if cfg!(windows) { 0 } else { job.turns };
        if !to(Frame {
            size,
            rgba,
            turns,
            at,
        }) {
            return Ok(());
        }
    }
    match any {
        true => Ok(()),
        false => Err("the decoder of the system found no pictures".into()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rows_of_pixels() {
        // two rows of one pixel, with four bytes between them
        let rows = [1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0, 9, 9, 9, 9];
        let down = super::rgba(&rows, 8, [1, 2]);
        assert_eq!(down, [3, 2, 1, 255, 6, 5, 4, 255]);
        let up = super::rgba(&rows, -8, [1, 2]);
        assert_eq!(up, [6, 5, 4, 255, 3, 2, 1, 255]);
    }
}
