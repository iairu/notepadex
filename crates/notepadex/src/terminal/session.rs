//! A shell or a task running in a pseudo-terminal (ConPTY on Windows), or
//! the terminal that somebody else shares (crate::collab), whose program
//! runs on their computer.

use super::screen::Screen;
#[cfg(not(target_arch = "wasm32"))]
use crate::shells::{Kind, Shell};
#[cfg(not(target_arch = "wasm32"))]
use nex_core::ssh::Server;
#[cfg(not(target_arch = "wasm32"))]
use nex_terminal::{client, pty, Spec};
#[cfg(not(target_arch = "wasm32"))]
use portable_pty::MasterPty;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{Read, Write};
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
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
    fn pty(self) -> nex_terminal::Size {
        nex_terminal::Size {
            rows: self.rows,
            cols: self.cols,
            width: (self.cell.0 * self.cols as f32) as u16,
            height: (self.cell.1 * self.rows as f32) as u16,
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
    /// It was made for others to type in, and is limited to what is shared.
    guest: bool,
}

/// Where the program runs.
enum Run {
    #[cfg(not(target_arch = "wasm32"))]
    Here(Box<Program>),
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
    held: Held,
    /// Its process.
    pid: Option<u32>,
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

/// Who holds the terminal of a program.
#[cfg(not(target_arch = "wasm32"))]
enum Held {
    /// This process: it ends with NotepadEX.
    Here {
        master: Box<dyn MasterPty + Send>,
        child: Box<dyn portable_pty::Child + Send + Sync>,
    },
    /// A process of its own (crate nex-terminal): it goes on without
    /// NotepadEX.
    Kept {
        host: client::Kept,
        /// The exit code, once it is known.
        code: Arc<AtomicI64>,
    },
}

/// No exit code yet.
#[cfg(not(target_arch = "wasm32"))]
const RUNS: i64 = i64::MIN;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
enum Input {
    Here {
        to: mpsc::Sender<Vec<u8>>,
        /// The bytes the program has not taken yet.
        waiting: Arc<AtomicUsize>,
    },
    Kept(client::Keys),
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
        Input::Here { to, waiting }
    }

    fn send(&self, bytes: &[u8]) {
        match self {
            Input::Here { to, waiting } => {
                waiting.fetch_add(bytes.len(), Ordering::Relaxed);
                let _ = to.send(bytes.to_vec());
            }
            Input::Kept(keys) => keys.typed(bytes),
        }
    }

    fn waiting(&self) -> usize {
        match self {
            Input::Here { waiting, .. } => waiting.load(Ordering::Relaxed),
            Input::Kept(keys) => keys.waiting(),
        }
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

/// How a shell is to outlive NotepadEX.
#[cfg(not(target_arch = "wasm32"))]
pub struct Keep {
    pub starter: client::Starter,
    pub place: client::Place,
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
        let hang_up = nex_core::container::hang_up(&mut argv).filter(|_| limits.is_none());
        let name = argv.first().ok_or("no command")?.clone();
        let spec = Spec {
            argv,
            env: env.to_vec(),
            dir,
            size: size.pty(),
            limits: limits.cloned(),
        };
        let mut s = Session::spawn(ctx, spec, size, name, None, None)?;
        s.program_mut().hang_up = hang_up;
        Ok(s)
    }

    /// A shell, marked by its script (crate::terminal::integration) when
    /// `marked`, with the variables `env`, restricted to `limits` when there
    /// are some (those of the distro, for a shell of WSL). `before` is what
    /// an earlier shell left on the screen. With `keep` it goes on when
    /// NotepadEX is gone.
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
        keep: Option<&Keep>,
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
                let program = start.argv.first().ok_or("no command")?;
                let mut env: Vec<_> = env.iter().cloned().chain(start.env).collect();
                if limits.is_some() {
                    // (it complains when it cannot write its settings)
                    if crate::shells::program_key(program) == "fish" {
                        start.argv.insert(1, "--no-config".into());
                    }
                    let own = [
                        // the scripts leave the user's own startup files out
                        (crate::tasks::RESTRICTED, "1"),
                        // and what was typed is kept nowhere
                        ("HISTFILE", ""),
                        ("fish_history", ""),
                    ];
                    env.extend(own.map(|(k, v)| (k.to_string(), v.to_string())));
                }
                let spec = Spec {
                    argv: start.argv,
                    env,
                    dir,
                    size: size.pty(),
                    limits: limits.cloned(),
                };
                let mut s = Session::spawn(ctx, spec, size, shell.name.clone(), before, keep)?;
                s.program_mut().hang_up = hang_up.filter(|_| limits.is_none());
                return Ok(s);
            }
            Kind::Wsl(distro) => distro,
        };
        // wsl.exe [-d <distro>] --cd <folder>: the user's login shell
        // there; --cd takes Windows and Linux paths
        let mut argv = vec!["wsl.exe".to_string()];
        if let Some(d) = distro {
            argv.extend(["-d".into(), d.clone()]);
        }
        let cd = dir
            .as_deref()
            .map(|d| match nex_core::wsl::locate(d) {
                Some((_, linux)) => linux,
                None => d.to_string_lossy().into_owned(),
            })
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "~".into());
        argv.extend(["--cd".into(), cd]);
        if let Some(limits) = limits {
            // (the login shell sets the PATH that the limits go by)
            let script = nex_core::there::sh(&limits.there(&limited_shell("")));
            let script = format!(
                "exec \"${{SHELL:-/bin/sh}}\" -lc {}",
                nex_core::ssh::quote(&script)
            );
            argv.extend(["-e", "/bin/sh", "-c", &script].map(String::from));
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
        let spec = Spec {
            argv,
            env: vec![("WSLENV".into(), list)],
            // wsl.exe is told the folder with --cd
            dir: None,
            size: size.pty(),
            limits: None,
        };
        let mut s = Session::spawn(ctx, spec, size, shell.name.clone(), before, keep)?;
        let p = s.program_mut();
        p.dir = dir;
        p.distro = distro.clone();
        Ok(s)
    }

    fn spawn(
        ctx: &egui::Context,
        mut spec: Spec,
        size: Size,
        name: String,
        before: Option<&str>,
        keep: Option<&Keep>,
    ) -> Result<Session, String> {
        // (one whose drive does not answer is passed over)
        spec.dir = spec.dir.filter(|d| crate::drives::is_dir(d) == Some(true));
        let mut first = Vec::new();
        if let Some(text) = before {
            first.extend(format!("{}\x1b[m\r\n", text.replace('\n', "\r\n")).into_bytes());
            if cfg!(windows) {
                // ConPTY starts with an empty screen: what was there goes
                // into the history
                first.extend("\r\n".repeat(size.rows as usize).into_bytes());
                first.extend(b"\x1b[H");
            }
        }
        let dir = pty::folder(spec.dir.as_deref());
        if let Some(k) = keep {
            match client::start(&k.starter, &k.place, &spec, &first) {
                Ok((host, events)) => {
                    // (so that this process follows what is chosen)
                    if let Some(s) = spec.limits.as_ref().and_then(|l| l.sites.as_ref()) {
                        nex_fence::set_code_sites(&s.id, Some(s.list.clone()));
                    }
                    let mut s = Session::connected(ctx, host, events, size, name);
                    s.program_mut().dir = dir;
                    return Ok(s);
                }
                Err(client::Error::Program(e)) => return Err(e),
                // then it ends with NotepadEX, as any other program
                Err(client::Error::Host(e)) => eprintln!("A terminal is not kept: {e}"),
            }
        }
        let pty::Pty {
            master,
            child,
            mut reader,
            writer,
        } = pty::start(&spec)?;
        let input = Input::start(writer);
        let mut screen = Screen::new(size.rows, size.cols);
        screen.set_cell(size.cell.0, size.cell.1);
        screen.feed(&first);
        let show = Show::new(ctx, screen, input.clone());
        let (screen, exited, tap) = (show.screen.clone(), show.exited.clone(), show.tap.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                show.output(&buf[..n]);
            }
            show.over();
        });
        Ok(Session {
            screen,
            size,
            name,
            run: Run::Here(Box::new(Program {
                input,
                pid: child.process_id(),
                held: Held::Here { master, child },
                exited,
                exit: None,
                dir,
                distro: None,
                hang_up: None,
                folder: None,
                there: None,
                tap,
            })),
            restricted: spec.limits.is_some(),
            guest: (spec.limits.as_ref()).is_some_and(|l| l.guest.is_some()),
        })
    }

    /// The shell that an earlier NotepadEX started and that still runs.
    /// `dir` is the folder it was in.
    pub fn attach(
        ctx: &egui::Context,
        hosts: &std::path::Path,
        id: &str,
        shell: &Shell,
        dir: Option<PathBuf>,
    ) -> Option<Session> {
        let (host, events) = client::attach(hosts, id)?;
        if let Some(id) = &host.info.sites {
            // what was chosen in the meantime
            if let Some(sites) = crate::restricted::sites_now(id) {
                nex_fence::set_code_sites(id, sites.clone());
                host.keys().sites(&sites);
            }
        }
        // (its size comes with the past: see `Show::begin`)
        let size = Size {
            rows: 1,
            cols: 1,
            ..Default::default()
        };
        let mut s = Session::connected(ctx, host, events, size, shell.name.clone());
        let p = s.program_mut();
        p.dir = dir;
        if let Kind::Wsl(distro) = &shell.kind {
            p.distro = distro.clone();
        }
        Some(s)
    }

    fn connected(
        ctx: &egui::Context,
        host: client::Kept,
        events: client::Events,
        size: Size,
        name: String,
    ) -> Session {
        let input = Input::Kept(host.keys().clone());
        if let Some(id) = &host.info.sites {
            sites::add(id, host.keys().clone());
        }
        let mut screen = Screen::new(size.rows, size.cols);
        screen.set_cell(size.cell.0, size.cell.1);
        let show = Show::new(ctx, screen, input.clone());
        let (screen, exited, tap) = (show.screen.clone(), show.exited.clone(), show.tap.clone());
        let code = Arc::new(AtomicI64::new(RUNS));
        let told = code.clone();
        std::thread::spawn(move || {
            // The past is drawn aside. What it asked the terminal was
            // answered then, or is asked no more.
            let mut past = Screen::new(size.rows, size.cols);
            for e in events {
                match e {
                    client::Event::Past(b) => drop(past.feed(&b)),
                    client::Event::PastSize(s) => {
                        past.set_cell(
                            s.width as f32 / s.cols.max(1) as f32,
                            s.height as f32 / s.rows.max(1) as f32,
                        );
                        past.resize(s.rows, s.cols);
                    }
                    client::Event::Now => {
                        let done = std::mem::replace(&mut past, Screen::new(1, 1));
                        show.begin(done);
                    }
                    client::Event::Output(b) => show.output(&b),
                    client::Event::Exit(c) => {
                        told.store(c.into(), Ordering::Relaxed);
                        show.ctx.request_repaint();
                    }
                    client::Event::Refused(c) => nex_fence::refused(c),
                }
            }
            show.over();
        });
        let (restricted, guest) = (host.info.restricted, host.info.guest);
        Session {
            screen,
            size,
            name,
            run: Run::Here(Box::new(Program {
                input,
                pid: host.info.pid,
                held: Held::Kept { host, code },
                exited,
                exit: None,
                dir: None,
                distro: None,
                hang_up: None,
                folder: None,
                there: None,
                tap,
            })),
            restricted,
            guest,
        }
    }

    /// The host of a program that goes on without NotepadEX.
    fn host(&self) -> Option<&client::Kept> {
        match &self.run {
            Run::Here(p) => match &p.held {
                Held::Kept { host, .. } => Some(host),
                Held::Here { .. } => None,
            },
            Run::Elsewhere(_) => None,
        }
    }

    /// Its name.
    pub fn kept(&self) -> Option<&str> {
        self.host().map(|h| h.id.as_str())
    }

    /// NotepadEX ends: the program goes on for `time`, for the next one to
    /// find. One that has ended is not kept.
    pub fn leave(&mut self, time: std::time::Duration) {
        if self.exit_code().is_some() {
            return;
        }
        if let Some(host) = self.host() {
            host.alone(time);
            host.hang_up();
        }
    }

    /// Waits until its host has heard what was said last.
    pub fn wait(&self, time: std::time::Duration) {
        if let Some(host) = self.host() {
            host.wait(time);
        }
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

    /// The server it was restricted on, and how.
    pub fn there(&self) -> Option<&(Server, nex_fence::Limits)> {
        match &self.run {
            Run::Here(p) => p.there.as_ref(),
            Run::Elsewhere(_) => None,
        }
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
            if p.input.waiting() < TYPED_AHEAD {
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
            guest: false,
        }
    }

    /// Whether it cannot open the user's other files, as far as is known.
    pub fn is_restricted(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((server, limits)) = self.there() {
            return !crate::restricted::ran_free(server, limits);
        }
        self.restricted
    }

    /// Whether it was made for others to type in, with limits.
    pub fn is_for_others(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((_, limits)) = self.there() {
            return limits.guest.is_some();
        }
        self.guest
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
            match &p.held {
                Held::Here { master, .. } => drop(master.resize(size.pty().into())),
                Held::Kept { host, .. } => host.resize(size.pty()),
            }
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
            Run::Here(p) => p.pid,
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
            match &mut p.held {
                Held::Here { child, .. } => drop(child.kill()),
                Held::Kept { host, .. } => host.end(),
            }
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
            .pid
            .and_then(|p| std::fs::read_link(format!("/proc/{p}/cwd")).ok())
        {
            return Some(d);
        }
        self.dir.clone()
    }

    fn exit_code(&mut self) -> Option<i32> {
        if self.exit.is_none() {
            self.exit = match &mut self.held {
                Held::Here { child, .. } => match child.try_wait() {
                    Ok(Some(status)) => Some(status.exit_code() as i32),
                    _ => None,
                },
                Held::Kept { code, .. } => i32::try_from(code.load(Ordering::Relaxed)).ok(),
            };
        }
        self.exit
    }
}

/// Shows what a program writes, from the thread that reads it.
#[cfg(not(target_arch = "wasm32"))]
struct Show {
    ctx: egui::Context,
    screen: Arc<Mutex<Screen>>,
    input: Input,
    tap: Arc<Mutex<Option<Tap>>>,
    exited: Arc<AtomicBool>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Show {
    fn new(ctx: &egui::Context, screen: Screen, input: Input) -> Show {
        Show {
            ctx: ctx.clone(),
            screen: Arc::new(Mutex::new(screen)),
            input,
            tap: Arc::default(),
            exited: Arc::default(),
        }
    }

    fn output(&self, bytes: &[u8]) {
        let mut screen = self.screen.lock().expect("terminal");
        let replies = screen.feed(bytes);
        // (while the screen is held: who takes a picture of it misses
        // nothing)
        if let Some(tap) = self.tap.lock().expect("terminal").as_mut() {
            tap(bytes);
        }
        drop(screen);
        if !replies.is_empty() {
            self.input.send(&replies);
        }
        self.ctx.request_repaint();
    }

    /// Shows `past`, in the size the terminal was given meanwhile. One of a
    /// single character was given none yet.
    fn begin(&self, mut past: Screen) {
        let mut screen = self.screen.lock().expect("terminal");
        let (rows, cols) = screen.vt().size();
        let cell = screen.cell();
        past.set_cell(cell.0, cell.1);
        if (rows.get(), cols.get()) != (1, 1) && past.vt().size() != (rows, cols) {
            past.resize(rows.get(), cols.get());
        }
        past.revision += screen.revision + 1;
        *screen = past;
        drop(screen);
        self.ctx.request_repaint();
    }

    fn over(&self) {
        self.exited.store(true, Ordering::Relaxed);
        self.ctx.request_repaint();
    }
}

/// The kept programs that are limited to some sites: their hosts are told
/// when the choice changes.
#[cfg(not(target_arch = "wasm32"))]
pub mod sites {
    use nex_terminal::client::Keys;
    use std::sync::Mutex;

    static HOSTS: Mutex<Vec<(String, Keys)>> = Mutex::new(Vec::new());

    pub(super) fn add(id: &str, keys: Keys) {
        let mut hosts = HOSTS.lock().unwrap_or_else(|e| e.into_inner());
        hosts.retain(|h| h.1.is_open());
        hosts.push((id.to_string(), keys));
    }

    /// The code of project `id` may connect to these now.
    pub fn changed(id: &str, sites: &Option<Vec<String>>) {
        let hosts = HOSTS.lock().unwrap_or_else(|e| e.into_inner());
        for (_, keys) in hosts.iter().filter(|h| h.0 == id) {
            keys.sites(sites);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // (a crash is no wish to end what runs)
        #[cfg(not(target_arch = "wasm32"))]
        if std::thread::panicking() && self.kept().is_some() {
            return;
        }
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
        let mut s = Session::shell(&ctx, None, size, &shell, &[], true, None, None, None).unwrap();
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
