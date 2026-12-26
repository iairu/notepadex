//! A program in a pseudo-terminal (ConPTY on Windows).

use crate::{Size, Spec};
use portable_pty::{Child, CommandBuilder, MasterPty, PtyPair, PtySize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub struct Pty {
    pub master: Box<dyn MasterPty + Send>,
    pub child: Box<dyn Child + Send + Sync>,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
}

impl From<Size> for PtySize {
    fn from(s: Size) -> PtySize {
        PtySize {
            rows: s.rows,
            cols: s.cols,
            pixel_width: s.width,
            pixel_height: s.height,
        }
    }
}

/// The variables every program in a terminal gets.
const VARIABLES: [(&str, &str); 3] = [
    ("TERM", "xterm-256color"),
    ("COLORTERM", "truecolor"),
    ("TERM_PROGRAM", "NotepadEX"),
];

/// Where a program starts: in the home folder when `dir` is not there.
pub fn folder(dir: Option<&Path>) -> Option<PathBuf> {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    dir.filter(|d| d.is_dir())
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os(home).map(PathBuf::from))
}

/// Starts the program.
pub fn start(spec: &Spec) -> Result<Pty, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let pair = portable_pty::native_pty_system()
        .openpty(spec.size.into())
        .map_err(|e| text(&e))?;
    // A program started where Ctrl+C is ignored hands that on to all it
    // starts: nothing in the terminal could be stopped with it.
    #[cfg(windows)]
    // SAFETY: no handler is given, this only sets how Ctrl+C is taken.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
    let child = spawn(spec, &pair)?;
    drop(pair.slave);
    Ok(Pty {
        reader: pair.master.try_clone_reader().map_err(|e| text(&e))?,
        writer: pair.master.take_writer().map_err(|e| text(&e))?,
        master: pair.master,
        child,
    })
}

fn spawn(spec: &Spec, pair: &PtyPair) -> Result<Box<dyn Child + Send + Sync>, String> {
    let (program, args) = spec.argv.split_first().ok_or("no command")?;
    let dir = folder(spec.dir.as_deref());
    let env = spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    let env = env.chain(VARIABLES);
    let Some(limits) = &spec.limits else {
        let mut c = CommandBuilder::new(program);
        c.args(args);
        for (k, v) in env {
            c.env(k, v);
        }
        if let Some(d) = dir {
            c.cwd(d);
        }
        return pair.slave.spawn_command(c).map_err(|e| e.to_string());
    };
    #[allow(unused_mut)]
    let mut limits = limits.clone();
    #[cfg(unix)]
    if let Some(g) = &mut limits.guest {
        g.tty = pair.master.tty_name();
    }
    let mut c = limits.command(Path::new(program))?;
    c.args(args).envs(env);
    if let Some(d) = &dir {
        c.current_dir(d);
    }
    #[cfg(unix)]
    {
        let tty = pair.master.tty_name().ok_or("the terminal has no name")?;
        nex_fence::in_terminal(&mut c, &tty).map_err(|e| e.to_string())?;
        Ok(Box::new(c.spawn().map_err(|e| e.to_string())?))
    }
    #[cfg(windows)]
    {
        let mut own = CommandBuilder::new(c.get_program());
        own.args(c.get_args());
        // only the variables the fence leaves
        own.env_clear();
        for (k, v) in std::env::vars_os() {
            own.env(k, v);
        }
        for (k, v) in c.get_envs() {
            match v {
                Some(v) => own.env(k, v),
                None => own.env_remove(k),
            }
        }
        if let Some(d) = dir {
            own.cwd(d);
        }
        pair.slave.spawn_command(own).map_err(|e| e.to_string())
    }
}
