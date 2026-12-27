//! The program `ffmpeg`, which is asked for pictures at a steady rate: they
//! come one after another, without their times.

use crate::{piece, Frame, Job, Running, Shared, RATE};
use std::io::Read;
use std::process::{Command, Stdio};

pub enum Error {
    /// It is not installed.
    Missing,
    Failed(String),
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Failed(e.to_string())
}

pub fn read(job: &Job, shared: &Shared, mut to: impl FnMut(Frame) -> bool) -> Result<(), Error> {
    let [w, h] = job.size;
    // (a name can begin with a dash or look like an address)
    let mut file = std::ffi::OsString::from("file:");
    file.push(&job.path);
    let mut command = Command::new("ffmpeg");
    command
        .args(["-nostdin", "-v", "error"])
        // a file may name others, on the web too: not followed
        .args(["-protocol_whitelist", "file"])
        .args(["-format_whitelist", "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm"])
        .arg("-noautorotate")
        .args(["-ss", &format!("{:.3}", job.from)])
        .arg("-i")
        .arg(file)
        .args(["-map", "0:v:0", "-vf"])
        .arg(format!("fps={RATE},scale={w}:{h}"))
        .args(["-pix_fmt", "rgba", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Error::Missing,
        _ => failed(e),
    })?;
    let (out, said) = (child.stdout.take(), child.stderr.take());
    let (Some(mut out), Some(said)) = (out, said) else {
        return Err(failed("ffmpeg has no output"));
    };
    if !shared.keep(Running::Program(child)) {
        return Ok(());
    }
    // (what it says is read meanwhile: a full pipe would hold it up)
    let said = std::thread::spawn(move || {
        let mut text = Vec::new();
        let mut said = said;
        let _ = said.by_ref().take(4000).read_to_end(&mut text);
        let _ = std::io::copy(&mut said, &mut std::io::sink());
        String::from_utf8_lossy(&text).into_owned()
    });
    let mut count = 0u32;
    while let Some(rgba) = piece(&mut out, w as usize * h as usize * 4) {
        let frame = Frame {
            size: [w as usize, h as usize],
            rgba,
            turns: job.turns,
            at: job.from + f64::from(count) / RATE,
        };
        count += 1;
        if !to(frame) {
            return Ok(());
        }
    }
    if count > 0 {
        return Ok(());
    }
    let said = said.join().unwrap_or_default();
    let why = said.lines().last().unwrap_or("it has no pictures").trim();
    Err(failed(format!("ffmpeg cannot read it: {why}")))
}
