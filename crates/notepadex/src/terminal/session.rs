//! A shell or a task running in a pseudo-terminal (ConPTY on Windows).

use super::screen::Screen;
use crate::shells::{Kind, Shell};
use portable_pty::{CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Rows and columns, and the size of a character cell in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
    pub cell: (f32, f32),
}

impl Default for Size {
    fn default() -> Size {
        Size {
            rows: 24,
            cols: 80,
            cell: (8.0, 16.0),
        }
    }
}

impl Size {
    fn pty(self) -> PtySize {
        PtySize {
            rows: self.rows,
            cols: self.cols,
            pixel_width: (self.cell.0 * self.cols as f32) as u16,
            pixel_height: (self.cell.1 * self.rows as f32) as u16,
        }
    }
}

pub struct Session {
    screen: Arc<Mutex<Screen>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    size: Size,
    exited: Arc<AtomicBool>,
    exit: Option<i32>,
    name: String,
    /// The folder it started in.
    dir: Option<PathBuf>,
    /// Its paths are those of this WSL distro.
    distro: Option<String>,
    /// The command that ends what runs in a dev container's terminal.
    hang_up: Option<Vec<String>>,
}

impl Session {
    /// A program (a task) in a terminal: `argv` in `dir` with `env`.
    pub fn program(
        ctx: &egui::Context,
        dir: Option<PathBuf>,
        size: Size,
        argv: &[String],
        env: &[(String, String)],
    ) -> Result<Session, String> {
        let mut argv = argv.to_vec();
        let hang_up = nex_core::container::hang_up(&mut argv);
        let (program, args) = argv.split_first().ok_or("no command")?;
        let mut c = CommandBuilder::new(program);
        c.args(args);
        for (k, v) in env {
            c.env(k, v);
        }
        let mut s = Session::spawn(ctx, dir, size, c, program.clone(), None)?;
        s.hang_up = hang_up;
        Ok(s)
    }

    /// A shell, marked by its script (crate::terminal::integration) when
    /// `marked`, with the variables `env`. `before` is what an earlier shell left on the screen.
    pub fn shell(
        ctx: &egui::Context,
        dir: Option<PathBuf>,
        size: Size,
        shell: &Shell,
        env: &[(String, String)],
        marked: bool,
        before: Option<&str>,
    ) -> Result<Session, String> {
        let distro = match &shell.kind {
            Kind::External(_) => return Err("it runs in Windows Terminal".into()),
            Kind::Program(argv) => {
                let mut start = marked
                    .then(|| {
                        super::integration::start(argv, &super::integration::dir(), |v| {
                            std::env::var(v).ok()
                        })
                    })
                    .flatten()
                    .unwrap_or_else(|| super::integration::Start {
                        argv: argv.clone(),
                        env: Vec::new(),
                    });
                let hang_up = nex_core::container::hang_up(&mut start.argv);
                let (program, args) = start.argv.split_first().ok_or("no command")?;
                let mut c = CommandBuilder::new(program);
                c.args(args);
                for (k, v) in env.iter().cloned().chain(start.env) {
                    c.env(k, v);
                }
                let mut s = Session::spawn(ctx, dir, size, c, shell.name.clone(), before)?;
                s.hang_up = hang_up;
                return Ok(s);
            }
            Kind::Wsl(distro) => distro,
        };
        // wsl.exe [-d <distro>] --cd <folder>: the user's login shell
        // there; --cd takes Windows and Linux paths
        let mut c = CommandBuilder::new("wsl.exe");
        if let Some(d) = distro {
            c.args(["-d", d]);
        }
        let cd = dir
            .as_deref()
            .map(|d| match nex_core::wsl::locate(d) {
                Some((_, linux)) => linux,
                None => d.to_string_lossy().into_owned(),
            })
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "~".into());
        c.args(["--cd", &cd]);
        // hand these on into the distro
        let mut list = std::env::var("WSLENV").unwrap_or_default();
        for v in ["TERM", "COLORTERM", "TERM_PROGRAM"] {
            if !list.split(':').any(|x| x.split('/').next() == Some(v)) {
                if !list.is_empty() {
                    list.push(':');
                }
                list.push_str(v);
            }
        }
        c.env("WSLENV", list);
        // wsl.exe is told the folder with --cd
        let mut s = Session::spawn(ctx, None, size, c, shell.name.clone(), before)?;
        s.dir = dir;
        s.distro = distro.clone();
        Ok(s)
    }

    fn spawn(
        ctx: &egui::Context,
        dir: Option<PathBuf>,
        size: Size,
        mut cmd: CommandBuilder,
        name: String,
        before: Option<&str>,
    ) -> Result<Session, String> {
        let pair = portable_pty::native_pty_system()
            .openpty(size.pty())
            .map_err(|e| e.to_string())?;
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "NotepadEX");
        let dir = dir.filter(|d| d.is_dir()).or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
        });
        if let Some(d) = &dir {
            cmd.cwd(d);
        }
        let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = Arc::new(Mutex::new(
            pair.master.take_writer().map_err(|e| e.to_string())?,
        ));
        let mut screen = Screen::new(size.rows, size.cols);
        screen.set_cell(size.cell.0, size.cell.1);
        if let Some(text) = before {
            let text = text.replace('\n', "\r\n");
            screen.feed(format!("{text}\x1b[m\r\n").as_bytes());
            if cfg!(windows) {
                // ConPTY starts with an empty screen: what was there goes
                // into the history
                screen.feed("\r\n".repeat(size.rows as usize).as_bytes());
                screen.feed(b"\x1b[H");
            }
        }
        let screen = Arc::new(Mutex::new(screen));
        let exited = Arc::new(AtomicBool::new(false));
        {
            let screen = screen.clone();
            let writer = writer.clone();
            let exited = exited.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let replies = screen.lock().expect("terminal").feed(&buf[..n]);
                            if !replies.is_empty() {
                                let mut w = writer.lock().expect("terminal");
                                let _ = w.write_all(&replies);
                                let _ = w.flush();
                            }
                            ctx.request_repaint();
                        }
                    }
                }
                exited.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            });
        }
        Ok(Session {
            screen,
            writer,
            master: pair.master,
            child,
            size,
            exited,
            exit: None,
            name,
            dir,
            distro: None,
            hang_up: None,
        })
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let mut w = self.writer.lock().expect("terminal");
        let _ = w.write_all(bytes);
        let _ = w.flush();
    }

    /// Returns whether the rows moved: the lines wrap anew.
    pub fn resize(&mut self, size: Size) -> bool {
        if self.size == size {
            return false;
        }
        let wrapped = self.size.cols != size.cols;
        let grid = (self.size.rows, self.size.cols) != (size.rows, size.cols);
        self.size = size;
        let mut screen = self.screen();
        screen.set_cell(size.cell.0, size.cell.1);
        if grid {
            screen.resize(size.rows, size.cols);
        }
        drop(screen);
        let _ = self.master.resize(size.pty());
        wrapped
    }

    pub fn screen(&self) -> MutexGuard<'_, Screen> {
        self.screen.lock().expect("terminal")
    }

    /// The screen, for a thread that writes it to disk.
    pub fn shared(&self) -> Arc<Mutex<Screen>> {
        self.screen.clone()
    }

    /// The title the shell set, else the shell's name.
    pub fn title(&self) -> String {
        let s = self.screen();
        match s.title() {
            "" => self.name.clone(),
            t => t.to_string(),
        }
    }

    /// The folder the shell is in now, as far as it tells; else the one it
    /// started in.
    pub fn cwd(&self) -> Option<PathBuf> {
        if let Some(d) = self.screen().cwd.clone() {
            return Some(match &self.distro {
                Some(n) if d.starts_with('/') => nex_core::wsl::Distro::new(n).windows_path(&d),
                _ => PathBuf::from(d),
            });
        }
        #[cfg(target_os = "linux")]
        if let Some(d) = self
            .child
            .process_id()
            .and_then(|p| std::fs::read_link(format!("/proc/{p}/cwd")).ok())
        {
            return Some(d);
        }
        self.dir.clone()
    }

    pub fn exited(&mut self) -> bool {
        self.exited.load(Ordering::Relaxed) || self.exit_code().is_some()
    }

    /// The exit code, once the program ended.
    pub fn exit_code(&mut self) -> Option<i32> {
        if self.exit.is_none() {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.exit = Some(status.exit_code() as i32);
            }
        }
        self.exit
    }

    pub fn kill(&mut self) {
        if let Some(argv) = self.hang_up.take() {
            if !self.exited() {
                nex_core::container::launch(&argv);
            }
        }
        let _ = self.child.kill();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn wait(s: &Session, what: &str, done: impl Fn(&mut Screen) -> bool) {
        for _ in 0..200 {
            if done(&mut s.screen()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("{what}: {}", s.screen().vt().contents());
    }

    /// Runs commands in `argv` (skipped when it is not installed) and
    /// looks at the marks.
    fn marks(argv: &[&str], exit_two: &str) {
        if !std::path::Path::new(argv[0]).is_file() {
            return;
        }
        let ctx = egui::Context::default();
        let shell = Shell {
            name: argv[0].into(),
            kind: Kind::Program(argv.iter().map(|s| s.to_string()).collect()),
            default: false,
        };
        let size = Size::default();
        let mut s =
            Session::shell(&ctx, Some("/usr".into()), size, &shell, &[], true, None).unwrap();
        wait(&s, "a prompt", |s| !s.marks.is_empty());
        std::thread::sleep(std::time::Duration::from_millis(400));
        s.write(b"cd /usr/bin\r");
        wait(&s, "a second prompt", |s| s.marks.len() >= 2);
        s.write(b"echo nex-$(echo 42)\r");
        wait(&s, "a third prompt", |s| s.marks.len() >= 3);
        s.write(format!("{exit_two}\r").as_bytes());
        wait(&s, "a fourth prompt", |s| s.marks.len() >= 4);
        // Enter alone is no command
        s.write(b"\r");
        std::thread::sleep(std::time::Duration::from_millis(400));
        let mut scr = s.screen();
        assert_eq!(scr.marks.len(), 4, "{:#?}", scr.marks);
        assert_eq!(scr.marks[0].command, "cd /usr/bin");
        assert_eq!(scr.marks[0].exit, Some(0));
        assert_eq!(scr.marks[1].command, "echo nex-$(echo 42)");
        assert_eq!(scr.output_of(1).as_deref(), Some("nex-42"));
        assert_eq!(scr.marks[1].cwd.as_deref(), Some("/usr/bin"));
        assert_eq!(scr.marks[2].command, exit_two);
        assert_eq!(scr.marks[2].exit, Some(2));
        assert!(scr.marks[3].pending());
    }

    #[test]
    fn bash_marks_commands() {
        marks(&["/bin/bash"], "(exit 2)");
    }

    #[test]
    fn zsh_marks_commands() {
        marks(&["/usr/bin/zsh"], "(exit 2)");
    }

    #[test]
    fn fish_marks_commands() {
        marks(&["/usr/bin/fish"], "sh -c 'exit 2'");
    }

    #[test]
    fn powershell_marks_commands() {
        marks(&["/usr/bin/pwsh", "-NoLogo"], "sh -c 'exit 2'");
    }
}

/// The shells of Windows, through ConPTY.
#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    fn run(argv: &[&str], fails: &str) -> Vec<crate::terminal::screen::Mark> {
        let ctx = egui::Context::default();
        let shell = Shell {
            name: argv[0].into(),
            kind: Kind::Program(argv.iter().map(|s| s.to_string()).collect()),
            default: false,
        };
        let size = Size::default();
        let mut s = Session::shell(&ctx, None, size, &shell, &[], true, None).unwrap();
        for (n, line) in ["echo nex42", fails, ""].iter().enumerate() {
            let mut there = false;
            for _ in 0..600 {
                if s.screen().marks.len() > n {
                    there = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            assert!(there, "{line}: {}", s.screen().vt().contents());
            std::thread::sleep(std::time::Duration::from_millis(700));
            if !line.is_empty() {
                s.write(format!("{line}\r").as_bytes());
            }
        }
        let marks = s.screen().marks.clone();
        marks
    }

    #[test]
    fn powershell_marks_commands() {
        let m = run(&["powershell.exe", "-NoLogo"], "cmd /c exit 2");
        assert_eq!(m[0].command, "echo nex42", "{m:#?}");
        assert_eq!(m[0].exit, Some(0), "{m:#?}");
        assert_eq!(m[1].exit, Some(2), "{m:#?}");
        assert!(m[0].cwd.is_some());
    }

    #[test]
    fn command_prompt_marks_commands() {
        let m = run(&["cmd.exe"], "cmd /c exit 2");
        assert_eq!(m[0].command, "echo nex42", "{m:#?}");
        assert!(!m[0].pending());
        assert!(!m[1].pending());
    }
}
