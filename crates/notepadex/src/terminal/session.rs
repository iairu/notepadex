//! A shell or a task running in a pseudo-terminal (ConPTY on Windows), or
//! the terminal that somebody else shares (crate::collab), whose program
//! runs on their computer.

use super::screen::Screen;
#[cfg(not(target_arch = "wasm32"))]
use crate::shells::{Kind, Shell};
#[cfg(not(target_arch = "wasm32"))]
use nex_core::ssh::Server;
#[cfg(not(target_arch = "wasm32"))]
use portable_pty::{CommandBuilder, MasterPty, PtySize};
#[cfg(not(target_arch = "wasm32"))]
use std::io::{Read, Write};
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};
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

#[cfg(not(target_arch = "wasm32"))]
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
    size: Size,
    name: String,
    run: Run,
    /// It cannot open the user's other files (crate::restricted).
    restricted: bool,
}

/// Where the program runs.
enum Run {
    #[cfg(not(target_arch = "wasm32"))]
    Here(Program),
    /// On another computer: what is typed is collected for it.
    Elsewhere(Vec<u8>),
}

/// Hears what a program writes, as it goes to the screen.
#[cfg(not(target_arch = "wasm32"))]
type Tap = Box<dyn FnMut(&[u8]) + Send>;

#[cfg(not(target_arch = "wasm32"))]
struct Program {
    /// To the thread that writes to it: a program that does not read must
    /// not hold up the window.
    input: Input,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    exited: Arc<AtomicBool>,
    exit: Option<i32>,
    /// The folder it started in.
    dir: Option<PathBuf>,
    /// Its paths are those of this WSL distro.
    distro: Option<String>,
    /// The command that ends what runs in a dev container's terminal.
    hang_up: Option<Vec<String>>,
    /// The folder on a server that its shell was opened for.
    folder: Option<PathBuf>,
    /// What a program on a server may open there.
    there: Option<(Server, nex_fence::Limits)>,
    tap: Arc<Mutex<Option<Tap>>>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
struct Input {
    to: mpsc::Sender<Vec<u8>>,
    /// The bytes the program has not taken yet.
    waiting: Arc<AtomicUsize>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Input {
    fn start(mut writer: Box<dyn Write + Send>) -> Input {
        let (to, from) = mpsc::channel::<Vec<u8>>();
        let waiting = Arc::new(AtomicUsize::new(0));
        let left = waiting.clone();
        std::thread::spawn(move || {
            for bytes in from {
                let _ = writer.write_all(&bytes);
                let _ = writer.flush();
                left.fetch_sub(bytes.len(), Ordering::Relaxed);
            }
        });
        Input { to, waiting }
    }

    fn send(&self, bytes: &[u8]) {
        self.waiting.fetch_add(bytes.len(), Ordering::Relaxed);
        let _ = self.to.send(bytes.to_vec());
    }
}

/// The script of a shell on a server that cannot open the user's files, in
/// folder `dir` unless that is empty: the user's shell, without the startup
/// files that are closed to it, which keeps nothing of what is typed.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn limited_shell(dir: &str) -> String {
    let cd = match dir {
        "" => String::new(),
        d => format!("cd {} 2>/dev/null; ", nex_core::ssh::quote(d)),
    };
    format!(
        r#"{cd}export {}=1 HISTFILE= fish_history=; s=${{SHELL:-/bin/sh}}
case ${{s##*/}} in
bash) export PS1='\u@\h:\w\$ '; exec "$s" --noprofile --norc;;
zsh) export PS1='%n@%m:%~%# '; exec "$s" -f;;
fish) exec "$s" --no-config;;
*) unset ENV; exec "$s";;
esac"#,
        crate::tasks::RESTRICTED
    )
}

/// What to start in a terminal.
#[cfg(not(target_arch = "wasm32"))]
enum Start {
    Free(CommandBuilder),
    /// Inside the fence (nex-fence).
    Limited(std::process::Command),
}

#[cfg(not(target_arch = "wasm32"))]
impl Start {
    fn run(
        self,
        pair: &portable_pty::PtyPair,
        dir: Option<&std::path::Path>,
    ) -> Result<Box<dyn portable_pty::Child + Send + Sync>, String> {
        let vars = [
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "NotepadEX"),
        ];
        let mut cmd = match self {
            Start::Free(cmd) => cmd,
            #[cfg(unix)]
            Start::Limited(mut cmd) => {
                cmd.envs(vars);
                if let Some(d) = dir {
                    cmd.current_dir(d);
                }
                let tty = pair.master.tty_name().ok_or("the terminal has no name")?;
                nex_fence::in_terminal(&mut cmd, &tty).map_err(|e| e.to_string())?;
                return Ok(Box::new(cmd.spawn().map_err(|e| e.to_string())?));
            }
            #[cfg(windows)]
            Start::Limited(cmd) => {
                let mut c = CommandBuilder::new(cmd.get_program());
                c.args(cmd.get_args());
                // only the variables the fence leaves
                c.env_clear();
                for (k, v) in std::env::vars_os() {
                    c.env(k, v);
                }
                for (k, v) in cmd.get_envs() {
                    match v {
                        Some(v) => c.env(k, v),
                        None => c.env_remove(k),
                    }
                }
                c
            }
        };
        for (k, v) in vars {
            cmd.env(k, v);
        }
        if let Some(d) = dir {
            cmd.cwd(d);
        }
        pair.slave.spawn_command(cmd).map_err(|e| e.to_string())
    }
}

/// The most that others type ahead of a program that does not read.
#[cfg(not(target_arch = "wasm32"))]
const TYPED_AHEAD: usize = 1 << 20;

#[cfg(not(target_arch = "wasm32"))]
impl Session {
    /// A program (a task) in a terminal: `argv` in `dir` with `env`,
    /// restricted to `limits` when there are some.
    pub fn program(
        ctx: &egui::Context,
        dir: Option<PathBuf>,
        size: Size,
        argv: &[String],
        env: &[(String, String)],
        limits: Option<&nex_fence::Limits>,
    ) -> Result<Session, String> {
        let mut argv = argv.to_vec();
        let hang_up = nex_core::container::hang_up(&mut argv);
        let (program, args) = argv.split_first().ok_or("no command")?;
        if let Some(limits) = limits {
            let mut c = limits.command(std::path::Path::new(program))?;
            c.args(args).envs(env.iter().map(|(k, v)| (k, v)));
            let mut s = Session::spawn(ctx, dir, size, Start::Limited(c), program.clone(), None)?;
            s.restricted = true;
            return Ok(s);
        }
        let mut c = CommandBuilder::new(program);
        c.args(args);
        for (k, v) in env {
            c.env(k, v);
        }
        let mut s = Session::spawn(ctx, dir, size, Start::Free(c), program.clone(), None)?;
        s.program_mut().hang_up = hang_up;
        Ok(s)
    }

    /// A shell, marked by its script (crate::terminal::integration) when
    /// `marked`, with the variables `env`, restricted to `limits` when there
    /// are some (those of the distro, for a shell of WSL). `before` is what
    /// an earlier shell left on the screen.
    #[allow(clippy::too_many_arguments)]
    pub fn shell(
        ctx: &egui::Context,
        dir: Option<PathBuf>,
        size: Size,
        shell: &Shell,
        env: &[(String, String)],
        marked: bool,
        limits: Option<&nex_fence::Limits>,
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
                if let Some(limits) = limits {
                    let mut c = limits.command(std::path::Path::new(program))?;
                    // (it complains when it cannot write its settings)
                    if crate::shells::program_key(program) == "fish" {
                        c.arg("--no-config");
                    }
                    c.args(args)
                        .envs(env.iter().cloned().chain(start.env))
                        // the scripts leave the user's own startup files out
                        .env(crate::tasks::RESTRICTED, "1")
                        // and what was typed is kept nowhere
                        .env("HISTFILE", "")
                        .env("fish_history", "");
                    let start = Start::Limited(c);
                    let mut s = Session::spawn(ctx, dir, size, start, shell.name.clone(), before)?;
                    s.restricted = true;
                    return Ok(s);
                }
                let mut c = CommandBuilder::new(program);
                c.args(args);
                for (k, v) in env.iter().cloned().chain(start.env) {
                    c.env(k, v);
                }
                let mut s =
                    Session::spawn(ctx, dir, size, Start::Free(c), shell.name.clone(), before)?;
                s.program_mut().hang_up = hang_up;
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
        if let Some(limits) = limits {
            // (the login shell sets the PATH that the limits go by)
            let script = nex_core::there::sh(&limits.there(&limited_shell("")));
            let script = format!(
                "exec \"${{SHELL:-/bin/sh}}\" -lc {}",
                nex_core::ssh::quote(&script)
            );
            c.args(["-e", "/bin/sh", "-c", &script]);
        }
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
        let mut s = Session::spawn(ctx, None, size, Start::Free(c), shell.name.clone(), before)?;
        let p = s.program_mut();
        p.dir = dir;
        p.distro = distro.clone();
        Ok(s)
    }

    fn spawn(
        ctx: &egui::Context,
        dir: Option<PathBuf>,
        size: Size,
        start: Start,
        name: String,
        before: Option<&str>,
    ) -> Result<Session, String> {
        let pair = portable_pty::native_pty_system()
            .openpty(size.pty())
            .map_err(|e| e.to_string())?;
        let dir = dir.filter(|d| d.is_dir()).or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
        });
        // A program started where Ctrl+C is ignored hands that on to all it
        // starts: nothing in the terminal could be stopped with it.
        #[cfg(windows)]
        // SAFETY: no handler is given, this only sets how Ctrl+C is taken.
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
        }
        let child = start.run(&pair, dir.as_deref())?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let input = Input::start(pair.master.take_writer().map_err(|e| e.to_string())?);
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
        let tap: Arc<Mutex<Option<Tap>>> = Arc::default();
        {
            let screen = screen.clone();
            let input = input.clone();
            let tap = tap.clone();
            let exited = exited.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let mut screen = screen.lock().expect("terminal");
                            let replies = screen.feed(&buf[..n]);
                            // (while the screen is held: who takes a
                            // picture of it misses nothing)
                            if let Some(tap) = tap.lock().expect("terminal").as_mut() {
                                tap(&buf[..n]);
                            }
                            drop(screen);
                            if !replies.is_empty() {
                                input.send(&replies);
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
            size,
            name,
            run: Run::Here(Program {
                input,
                master: pair.master,
                child,
                exited,
                exit: None,
                dir,
                distro: None,
                hang_up: None,
                folder: None,
                there: None,
                tap,
            }),
            restricted: false,
        })
    }

    fn program_mut(&mut self) -> &mut Program {
        match &mut self.run {
            Run::Here(p) => p,
            Run::Elsewhere(_) => unreachable!("it was just started here"),
        }
    }

    /// The program runs on `server`, within `limits`.
    pub fn restricted_on(&mut self, server: Server, limits: nex_fence::Limits) {
        self.program_mut().there = Some((server, limits));
    }

    /// Its shell was opened for `folder`, which is on a server.
    pub fn opened_for(&mut self, folder: PathBuf) {
        self.program_mut().folder = Some(folder);
    }

    /// Has `tap` hear what the program writes, or nobody.
    pub fn set_tap(&self, tap: Option<Tap>) {
        if let Run::Here(p) = &self.run {
            *p.tap.lock().expect("terminal") = tap;
        }
    }

    /// What somebody else types. It is dropped when the program has not
    /// read a lot already.
    pub fn write_for_others(&mut self, bytes: &[u8]) {
        if let Run::Here(p) = &self.run {
            if p.input.waiting.load(Ordering::Relaxed) < TYPED_AHEAD {
                p.input.send(bytes);
            }
        }
    }
}

impl Session {
    /// The terminal that somebody else shares.
    pub fn elsewhere(name: String, rows: u16, cols: u16) -> Session {
        Session {
            screen: Arc::new(Mutex::new(Screen::new(rows, cols))),
            size: Size {
                rows,
                cols,
                ..Default::default()
            },
            name,
            run: Run::Elsewhere(Vec::new()),
            restricted: false,
        }
    }

    /// Whether it cannot open the user's other files, as far as is known.
    pub fn is_restricted(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Run::Here(Program {
            there: Some((server, limits)),
            ..
        }) = &self.run
        {
            return !crate::restricted::ran_free(server, limits);
        }
        self.restricted
    }

    pub fn is_elsewhere(&self) -> bool {
        matches!(self.run, Run::Elsewhere(_))
    }

    /// What was typed for the program on the other computer.
    pub fn take_typed(&mut self) -> Vec<u8> {
        match &mut self.run {
            Run::Elsewhere(typed) => std::mem::take(typed),
            #[cfg(not(target_arch = "wasm32"))]
            Run::Here(_) => Vec::new(),
        }
    }

    /// What the program on the other computer wrote. What it asks the
    /// terminal is answered there.
    pub fn show(&mut self, bytes: &[u8]) {
        self.screen().feed(bytes);
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn write(&mut self, bytes: &[u8]) {
        match &mut self.run {
            #[cfg(not(target_arch = "wasm32"))]
            Run::Here(p) => p.input.send(bytes),
            Run::Elsewhere(typed) => typed.extend(bytes),
        }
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
        #[cfg(not(target_arch = "wasm32"))]
        if let Run::Here(p) = &self.run {
            let _ = p.master.resize(size.pty());
        }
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
    /// started in. None when that is on another computer.
    pub fn cwd(&self) -> Option<PathBuf> {
        match &self.run {
            #[cfg(not(target_arch = "wasm32"))]
            Run::Here(p) => p.cwd(self.screen().cwd.clone()),
            Run::Elsewhere(_) => None,
        }
    }

    pub fn exited(&mut self) -> bool {
        match &mut self.run {
            #[cfg(not(target_arch = "wasm32"))]
            Run::Here(p) => p.exited.load(Ordering::Relaxed) || p.exit_code().is_some(),
            Run::Elsewhere(_) => false,
        }
    }

    /// The exit code, once the program ended.
    pub fn exit_code(&mut self) -> Option<i32> {
        match &mut self.run {
            #[cfg(not(target_arch = "wasm32"))]
            Run::Here(p) => p.exit_code(),
            Run::Elsewhere(_) => None,
        }
    }

    /// The process that runs in it, when it is on this computer.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn process_id(&self) -> Option<u32> {
        match &self.run {
            Run::Here(p) => p.child.process_id(),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    pub fn kill(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Run::Here(p) = &mut self.run {
            if let Some(argv) = p.hang_up.take() {
                if !p.exited.load(Ordering::Relaxed) && p.exit_code().is_none() {
                    nex_core::container::launch(&argv);
                }
            }
            let _ = p.child.kill();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Program {
    fn cwd(&self, told: Option<String>) -> Option<PathBuf> {
        // (what a server's shell tells is no folder here)
        if self.folder.is_some() {
            return self.folder.clone();
        }
        if let Some(d) = told {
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

    fn exit_code(&mut self) -> Option<i32> {
        if self.exit.is_none() {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.exit = Some(status.exit_code() as i32);
            }
        }
        self.exit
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
        let mut s = Session::shell(
            &ctx,
            Some("/usr".into()),
            size,
            &shell,
            &[],
            true,
            None,
            None,
        )
        .unwrap();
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
        let mut s = Session::shell(&ctx, None, size, &shell, &[], true, None, None).unwrap();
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
