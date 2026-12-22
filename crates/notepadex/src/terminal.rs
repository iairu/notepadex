//! Beyond Notepad++: View > Terminal, a shell docked under the editor as in
//! Zed and VS Code. The shell runs in a pseudo-terminal (ConPTY on
//! Windows), and vt100 keeps the screen its output draws, colours,
//! full-screen programs and scrollback included. The web app has none.

use crate::app::App;
use egui::{pos2, FontId, Rect, Sense, Ui};
#[cfg(not(target_arch = "wasm32"))]
use egui::{vec2, Align2, Color32, Stroke};

pub const CMD_TERMINAL: i32 = 900_400;
pub const CMD_TERMINAL_NEW: i32 = 900_401;
pub const CMD_TERMINAL_RUN_SELECTION: i32 = 900_402;
pub const CMD_TERMINAL_HERE: i32 = 900_403;
/// A shell of the default WSL distro (Windows).
pub const CMD_TERMINAL_WSL: i32 = 900_404;
/// A shell of the n-th WSL distro: `CMD_TERMINAL_WSL_DISTRO + n` (palette).
pub const CMD_TERMINAL_WSL_DISTRO: i32 = 900_410;
const MAX_DISTROS: i32 = 32;
pub const CMD_TERMINAL_FIRST: i32 = CMD_TERMINAL;
pub const CMD_TERMINAL_LAST: i32 = CMD_TERMINAL_WSL_DISTRO + MAX_DISTROS - 1;

/// View > Terminal: its entries.
pub const MENU: &[(&str, i32)] = &[
    ("Show Terminal", CMD_TERMINAL),
    ("New Terminal", CMD_TERMINAL_NEW),
    ("Terminal in Document's Folder", CMD_TERMINAL_HERE),
    ("New WSL Terminal", CMD_TERMINAL_WSL),
    ("Run Selection in Terminal", CMD_TERMINAL_RUN_SELECTION),
];

pub fn handles(id: i32) -> bool {
    (CMD_TERMINAL_FIRST..=CMD_TERMINAL_LAST).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    #[cfg(not(target_arch = "wasm32"))]
    let distros = nex_core::wsl::distros();
    #[cfg(target_arch = "wasm32")]
    let distros: Vec<String> = Vec::new();
    MENU.iter()
        .map(|(t, id)| (format!("Terminal: {t}"), *id))
        .chain(
            distros
                .into_iter()
                .take(MAX_DISTROS as usize)
                .enumerate()
                .map(|(i, d)| {
                    (
                        format!("Terminal: New WSL Terminal ({d})"),
                        CMD_TERMINAL_WSL_DISTRO + i as i32,
                    )
                }),
        )
}

/// The terminal's name in the docking manager.
const DOCK_KEY: &str = "terminal";

/// The id the terminal has the keyboard focus under.
fn focus_id() -> egui::Id {
    egui::Id::unique("nex_terminal")
}

/// Whether the terminal has the keyboard: the editor's shortcuts then
/// leave the keys to the shell.
pub fn has_focus(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(focus_id()))
}

#[derive(Default)]
pub struct Terminal {
    /// Shown under the editor.
    pub open: bool,
    /// Give it the keyboard on the next frame.
    focus: bool,
    /// Rows scrolled back into the history.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    scrolled: usize,
    #[cfg(not(target_arch = "wasm32"))]
    session: Option<native::Session>,
    /// Tasks run in terminals of their own (crate::tasks), the latest
    /// last.
    #[cfg(not(target_arch = "wasm32"))]
    pub tasks: Vec<TaskTerminal>,
    /// The task terminal shown, else the shell.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub showing: Option<usize>,
    /// The list of shells a new terminal offers, while it is shown.
    #[cfg(not(target_arch = "wasm32"))]
    picker: Option<Picker>,
    /// The shell picked last: the list offers it first next time, and
    /// Run Selection starts it.
    #[cfg(not(target_arch = "wasm32"))]
    last: Option<crate::shells::Shell>,
}

/// Choose a shell: the shells of the machine (crate::shells), one picked
/// with the arrow keys and Enter, a digit or a click.
#[cfg(not(target_arch = "wasm32"))]
struct Picker {
    shells: Vec<crate::shells::Shell>,
    sel: usize,
    /// The folder the shell starts in.
    dir: Option<std::path::PathBuf>,
}

/// Whether the list only says that a dev container is starting.
#[cfg(not(target_arch = "wasm32"))]
fn waits(p: &Picker) -> bool {
    matches!(&p.shells[..], [s] if s.kind == crate::shells::Kind::Program(Vec::new()))
}

/// A task running, or run, in a terminal of its own.
#[cfg(not(target_arch = "wasm32"))]
pub struct TaskTerminal {
    pub label: String,
    /// The command line, shown in the caption's tooltip.
    pub command: String,
    session: native::Session,
    /// Its exit code once it ended.
    pub exit: Option<i32>,
    /// Close it when it ends: always, or when it succeeded.
    pub hide: crate::tasks::Hide,
}

/// Starts a task in a terminal of its own: `argv` in `cwd` with `env`.
/// A finished terminal of the same label is reused unless `new_terminal`;
/// one still running is shown again unless `concurrent`.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
pub fn spawn_task(
    app: &mut App,
    ctx: &egui::Context,
    label: &str,
    command: &str,
    argv: Vec<String>,
    cwd: Option<std::path::PathBuf>,
    env: Vec<(String, String)>,
    reveal: crate::tasks::Reveal,
    hide: crate::tasks::Hide,
    new_terminal: bool,
    concurrent: bool,
) -> Result<(), String> {
    use crate::tasks::Reveal;
    let t = &mut app.terminal;
    if !concurrent {
        if let Some(i) = t
            .tasks
            .iter()
            .position(|k| k.label == label && k.exit.is_none())
        {
            if reveal != Reveal::Never {
                t.showing = Some(i);
                t.open = true;
                t.focus = reveal == Reveal::Always;
            }
            return Ok(());
        }
    }
    let session = native::Session::start_program(ctx, cwd, 24, 80, argv, env)?;
    let task = TaskTerminal {
        label: label.to_string(),
        command: command.to_string(),
        session,
        exit: None,
        hide,
    };
    let reuse = (!new_terminal)
        .then(|| {
            t.tasks
                .iter()
                .position(|k| k.label == label && k.exit.is_some())
        })
        .flatten();
    let i = match reuse {
        Some(i) => {
            t.tasks[i] = task;
            i
        }
        None => {
            t.tasks.push(task);
            // at most 16 kept: finished ones go first
            while t.tasks.len() > 16 {
                match t.tasks.iter().position(|k| k.exit.is_some()) {
                    Some(j) => {
                        t.tasks.remove(j);
                    }
                    None => break,
                }
            }
            t.tasks.len() - 1
        }
    };
    if reveal != Reveal::Never {
        t.showing = Some(i);
        t.open = true;
        t.focus = reveal == Reveal::Always;
    }
    Ok(())
}

/// Notes the tasks that ended, and closes those that hide when they do.
/// Returns the labels and exit codes of those that ended this frame.
#[cfg(not(target_arch = "wasm32"))]
pub fn poll_tasks(app: &mut App) -> Vec<(String, i32)> {
    use crate::tasks::Hide;
    let mut ended = Vec::new();
    for k in &mut app.terminal.tasks {
        if k.exit.is_none() {
            if let Some(code) = k.session.exit_code() {
                k.exit = Some(code);
                ended.push((k.label.clone(), code));
            }
        }
    }
    let t = &mut app.terminal;
    let shown = t
        .showing
        .and_then(|i| t.tasks.get(i))
        .map(|k| k.label.clone());
    t.tasks.retain(|k| {
        !matches!(
            (k.exit, k.hide),
            (Some(_), Hide::Always) | (Some(0), Hide::OnSuccess)
        )
    });
    t.showing = shown.and_then(|l| t.tasks.iter().position(|k| k.label == l));
    ended
}

/// The tasks running now (label), for the Run menu.
#[cfg(not(target_arch = "wasm32"))]
pub fn running_tasks(app: &App) -> Vec<String> {
    app.terminal
        .tasks
        .iter()
        .filter(|k| k.exit.is_none())
        .map(|k| k.label.clone())
        .collect()
}

/// Stops the running task terminal shown (or the last one running).
#[cfg(not(target_arch = "wasm32"))]
pub fn stop_task(app: &mut App) -> bool {
    let t = &mut app.terminal;
    let i = t
        .showing
        .filter(|&i| t.tasks.get(i).is_some_and(|k| k.exit.is_none()))
        .or_else(|| t.tasks.iter().rposition(|k| k.exit.is_none()));
    match i {
        Some(i) => {
            t.tasks[i].session.kill();
            true
        }
        None => false,
    }
}

/// Runs a command of [`MENU`].
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "The terminal is not available in the web app");
        return;
    }
    match id {
        CMD_TERMINAL => {
            app.terminal.open = !app.terminal.open || !has_focus(ctx);
            app.terminal.focus = app.terminal.open;
            if !app.terminal.open {
                app.tab().view.focus = true;
            }
        }
        CMD_TERMINAL_NEW | CMD_TERMINAL_HERE => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let dir = if id == CMD_TERMINAL_HERE {
                    app.tab()
                        .doc
                        .path
                        .as_deref()
                        .and_then(|p| p.parent())
                        .map(Into::into)
                } else {
                    None
                };
                open_picker(app, dir);
            }
            app.terminal.open = true;
            app.terminal.focus = true;
        }
        _ if id == CMD_TERMINAL_WSL || id >= CMD_TERMINAL_WSL_DISTRO => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                if !cfg!(windows) {
                    app.notify(ctx, "WSL is a part of Windows");
                    return;
                }
                let distro = if id == CMD_TERMINAL_WSL {
                    None
                } else {
                    let list = nex_core::wsl::distros();
                    match list.get((id - CMD_TERMINAL_WSL_DISTRO) as usize) {
                        Some(d) => Some(d.clone()),
                        None => return,
                    }
                };
                let dir = start_dir(app);
                app.terminal.session = None;
                app.terminal.picker = None;
                match native::Session::start(ctx, dir, 24, 80, Some(distro)) {
                    Ok(s) => app.terminal.session = Some(s),
                    Err(e) => app.notify(ctx, format!("The WSL terminal could not start: {e}")),
                }
            }
            app.terminal.open = true;
            app.terminal.focus = true;
        }
        CMD_TERMINAL_RUN_SELECTION => {
            let doc = &app.tab().doc;
            let text = if doc.sel.is_empty() {
                doc.line_text(doc.line_of(doc.sel.caret))
            } else {
                doc.selected_text()
            };
            app.terminal.open = true;
            #[cfg(not(target_arch = "wasm32"))]
            {
                if app.terminal.session.as_ref().is_none_or(|s| s.exited()) {
                    start(app, ctx, None);
                }
                if let Some(s) = &mut app.terminal.session {
                    let text = text.replace("\r\n", "\r").replace('\n', "\r");
                    s.write(text.trim_end_matches('\r').as_bytes());
                    s.write(b"\r");
                }
            }
            #[cfg(target_arch = "wasm32")]
            let _ = text;
        }
        _ => {}
    }
}

/// A new shell in folder `dir`, shown: the list of shells first.
pub fn open_in(app: &mut App, ctx: &egui::Context, dir: std::path::PathBuf) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        open_picker(app, Some(dir));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ctx, dir);
    app.terminal.open = true;
    app.terminal.focus = true;
}

/// The folder a new shell starts in: the active document's, else the first
/// folder of Folder as Workspace, else the home folder.
#[cfg(not(target_arch = "wasm32"))]
fn start_dir(app: &App) -> Option<std::path::PathBuf> {
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    crate::git::current_root(app)
        .or_else(|| app.panels.folders.first().cloned())
        .or_else(|| tab.doc.path.as_deref()?.parent().map(Into::into))
}

/// The session shown: the task terminal picked, else the shell.
#[cfg(not(target_arch = "wasm32"))]
fn active(t: &Terminal) -> Option<&native::Session> {
    match t.showing.and_then(|i| t.tasks.get(i)) {
        Some(k) => Some(&k.session),
        None => t.session.as_ref(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn active_mut(t: &mut Terminal) -> (Option<&mut native::Session>, &mut usize) {
    let session = match t.showing.filter(|&i| i < t.tasks.len()) {
        Some(i) => Some(&mut t.tasks[i].session),
        None => t.session.as_mut(),
    };
    (session, &mut t.scrolled)
}

/// The shell of a folder on a server: the user's login shell there, over
/// `ssh` with a terminal, in that folder (crate::remote). `ssh` asks for a
/// password in the terminal itself when it needs one.
#[cfg(not(target_arch = "wasm32"))]
fn remote_shell(dir: &std::path::Path) -> Option<crate::shells::Shell> {
    let (server, path) = nex_core::ssh::locate(dir)?;
    let container = server.is_container();
    let script = format!(
        "cd {} 2>/dev/null; exec \"${{SHELL:-/bin/sh}}\"{}",
        nex_core::ssh::quote(&path),
        // a container's commands have the login shell's environment
        if container { "" } else { " -l" }
    );
    Some(crate::shells::Shell {
        name: if container {
            format!("Dev Container: {}", server.host)
        } else {
            format!("SSH: {server}")
        },
        kind: crate::shells::Kind::Program(remote_argv(&server, &script)),
        default: false,
    })
}

/// The program that runs `script` on `server` in a terminal.
#[cfg(not(target_arch = "wasm32"))]
pub fn remote_argv(server: &nex_core::ssh::Server, script: &str) -> Vec<String> {
    let mut argv = vec![nex_core::ssh::program(server)
        .to_string_lossy()
        .into_owned()];
    argv.extend(nex_core::ssh::args(server, script, true));
    argv
}

/// Whether `dir` is in a dev container that is not up yet: a shell there
/// would hold the window until it is.
#[cfg(not(target_arch = "wasm32"))]
pub fn container_starting(dir: Option<&std::path::Path>) -> bool {
    dir.and_then(nex_core::ssh::locate)
        .is_some_and(|(s, _)| s.is_container() && nex_core::container::cached(&s).is_none())
}

#[cfg(not(target_arch = "wasm32"))]
pub const CONTAINER_STARTING: &str = "Waiting for the dev container to start...";

/// Shows the list of shells; the one picked starts in `dir` (else
/// [`start_dir`]). The distro of a folder inside WSL comes first, then
/// the shell picked last, then the default one.
#[cfg(not(target_arch = "wasm32"))]
fn open_picker(app: &mut App, dir: Option<std::path::PathBuf>) {
    use crate::shells::Kind;
    let mut shells = crate::shells::detect();
    let dir = dir.or_else(|| start_dir(app));
    if container_starting(dir.as_deref()) {
        // a line that says so, in the list's place until it is up
        app.terminal.picker = Some(Picker {
            shells: vec![crate::shells::Shell {
                name: CONTAINER_STARTING.into(),
                kind: Kind::Program(Vec::new()),
                default: false,
            }],
            sel: 0,
            dir,
        });
        app.terminal.showing = None;
        app.terminal.open = true;
        return;
    }
    // a folder on a server: its shell there comes first
    if let Some(remote) = dir.as_deref().and_then(remote_shell) {
        shells.insert(0, remote);
        app.terminal.picker = Some(Picker {
            shells,
            sel: 0,
            dir,
        });
        app.terminal.showing = None;
        app.terminal.open = true;
        app.terminal.focus = true;
        return;
    }
    let distro = dir
        .as_deref()
        .and_then(nex_core::wsl::locate)
        .map(|(d, _)| d.name);
    let sel = distro
        .and_then(|d| {
            shells
                .iter()
                .position(|s| matches!(&s.kind, Kind::Wsl(Some(x)) if x.eq_ignore_ascii_case(&d)))
        })
        .or_else(|| {
            let last = app.terminal.last.as_ref()?;
            shells
                .iter()
                .position(|s| s.name == last.name && s.kind == last.kind)
        })
        .or_else(|| shells.iter().position(|s| s.default))
        .unwrap_or(0);
    app.terminal.picker = Some(Picker { shells, sel, dir });
    app.terminal.showing = None;
    app.terminal.open = true;
    app.terminal.focus = true;
}

/// A shell started without asking (Run Selection): the distro's in a
/// folder inside WSL, else the one picked last, else the default one.
#[cfg(not(target_arch = "wasm32"))]
fn start(app: &mut App, ctx: &egui::Context, dir: Option<std::path::PathBuf>) {
    use crate::shells::{Kind, Shell};
    let dir = dir.or_else(|| start_dir(app));
    if container_starting(dir.as_deref()) {
        app.notify(ctx, CONTAINER_STARTING);
        return;
    }
    if let Some(remote) = dir.as_deref().and_then(remote_shell) {
        launch(app, ctx, None, &remote);
        return;
    }
    let shell = match dir.as_deref().and_then(nex_core::wsl::locate) {
        Some((d, _)) => Shell {
            name: format!("WSL: {}", d.name),
            kind: Kind::Wsl(Some(d.name)),
            default: false,
        },
        None => app.terminal.last.clone().unwrap_or_else(|| {
            let list = crate::shells::detect();
            list.iter()
                .find(|s| s.default && !matches!(s.kind, Kind::External(_)))
                .or_else(|| list.iter().find(|s| !matches!(s.kind, Kind::External(_))))
                .cloned()
                .unwrap_or_else(|| list[0].clone())
        }),
    };
    launch(app, ctx, dir, &shell);
}

/// Starts `shell` in `dir` as the terminal's shell; one that runs in
/// Windows Terminal opens there.
#[cfg(not(target_arch = "wasm32"))]
fn launch(
    app: &mut App,
    ctx: &egui::Context,
    dir: Option<std::path::PathBuf>,
    shell: &crate::shells::Shell,
) {
    use crate::shells::Kind;
    if shell.kind == Kind::Program(Vec::new()) {
        // the dev container is starting: the list stays
        open_picker(app, dir);
        return;
    }
    // a remote folder's stand-in is no place to work in
    let dir = dir.filter(|d| nex_core::ssh::locate(d).is_none());
    let result = match &shell.kind {
        Kind::External(argv) => {
            let Some((exe, args)) = argv.split_first() else {
                return;
            };
            match std::process::Command::new(exe).args(args).spawn() {
                Ok(_) => {
                    app.terminal.last = Some(shell.clone());
                    app.notify(ctx, format!("{} opened in Windows Terminal", shell.name));
                }
                Err(e) => app.notify(ctx, format!("{} could not start: {e}", shell.name)),
            }
            return;
        }
        Kind::Wsl(distro) => native::Session::start(ctx, dir, 24, 80, Some(distro.clone())),
        Kind::Program(argv) => {
            native::Session::start_program(ctx, dir, 24, 80, argv.clone(), Vec::new())
        }
    };
    match result {
        Ok(mut s) => {
            s.set_name(&shell.name);
            app.terminal.session = Some(s);
            app.terminal.showing = None;
            app.terminal.picker = None;
            // a server's shell is offered by its folder, not remembered
            if !["SSH: ", "Dev Container: "]
                .iter()
                .any(|p| shell.name.starts_with(p))
            {
                app.terminal.last = Some(shell.clone());
            }
        }
        Err(e) => app.notify(ctx, format!("{} could not start: {e}", shell.name)),
    }
}

/// The list of shells in the terminal's place: the arrow keys move,
/// Enter (or a digit, or a click) starts one, Escape goes back.
#[cfg(not(target_arch = "wasm32"))]
fn picker_ui(app: &mut App, ui: &mut Ui, body: Rect) {
    let t = app.theme;
    let ctx = ui.ctx().clone();
    let id = focus_id();
    let resp = ui.interact(body, id, Sense::click());
    if resp.clicked() || std::mem::take(&mut app.terminal.focus) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
    }
    let Some(p) = app.terminal.picker.as_mut() else {
        return;
    };
    let n = p.shells.len();
    if n == 0 {
        app.terminal.picker = None;
        return;
    }
    let row_h = 22.0;
    let pad = 8.0;
    let head_h = 26.0;
    let visible = (((body.height() - head_h - pad) / row_h).floor() as usize).max(1);
    let mut chosen = None;
    let mut cancel = false;
    if focused {
        let events = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => match key {
                    egui::Key::ArrowUp => p.sel = (p.sel + n - 1) % n,
                    egui::Key::ArrowDown => p.sel = (p.sel + 1) % n,
                    egui::Key::Tab if modifiers.shift => p.sel = (p.sel + n - 1) % n,
                    egui::Key::Tab => p.sel = (p.sel + 1) % n,
                    egui::Key::Home => p.sel = 0,
                    egui::Key::End => p.sel = n - 1,
                    egui::Key::PageUp => p.sel = p.sel.saturating_sub(visible),
                    egui::Key::PageDown => p.sel = (p.sel + visible).min(n - 1),
                    egui::Key::Enter | egui::Key::Space => chosen = Some(p.sel),
                    egui::Key::Escape => cancel = true,
                    _ => {}
                },
                egui::Event::Text(text) => {
                    let Some(c) = text.chars().next() else {
                        continue;
                    };
                    if let Some(d) = c.to_digit(10).filter(|&d| d >= 1) {
                        if (d as usize) <= n {
                            chosen = Some(d as usize - 1);
                        }
                    } else if !c.is_whitespace() {
                        // a letter: the next shell of that letter
                        let c = c.to_lowercase().to_string();
                        if let Some(i) = (1..=n)
                            .map(|k| (p.sel + k) % n)
                            .find(|&i| p.shells[i].name.to_lowercase().starts_with(&c))
                        {
                            p.sel = i;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let painter = ui.painter_at(body);
    painter.rect_filled(body, 0.0, t.ctrl_bg);
    painter.text(
        pos2(body.left() + pad, body.top() + pad),
        Align2::LEFT_TOP,
        "Choose a shell",
        FontId::proportional(13.0),
        t.text,
    );
    painter.text(
        pos2(body.right() - pad, body.top() + pad),
        Align2::RIGHT_TOP,
        "↑↓ move   Enter open   1-9 pick   Esc cancel",
        FontId::proportional(12.0),
        t.dim_text,
    );
    let first = if p.sel >= visible {
        p.sel + 1 - visible
    } else {
        0
    };
    let name_w = p
        .shells
        .iter()
        .map(|s| {
            ui.fonts_mut(|f| {
                f.layout_no_wrap(s.name.clone(), FontId::proportional(13.0), t.text)
                    .size()
                    .x
            })
        })
        .fold(0.0f32, f32::max);
    for (i, s) in p.shells.iter().enumerate().skip(first).take(visible) {
        let top = body.top() + head_h + pad + (i - first) as f32 * row_h;
        let r = Rect::from_min_max(
            pos2(body.left() + pad, top),
            pos2(body.right() - pad, top + row_h),
        );
        let row = ui.interact(r, id.with(("shell", i)), Sense::click());
        let selected = i == p.sel;
        crate::a11y::item(&row, &s.name, selected);
        if row.clicked() {
            chosen = Some(i);
        }
        if selected {
            painter.rect_filled(r, 2.0, t.selection);
            if focused {
                painter.rect_stroke(r, 2.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            }
        } else if row.hovered() {
            painter.rect_filled(r, 2.0, t.hot_bg);
        }
        let y = r.center().y;
        let x = r.left() + 6.0;
        if i < 9 {
            painter.text(
                pos2(x, y),
                Align2::LEFT_CENTER,
                format!("{}", i + 1),
                FontId::monospace(12.0),
                t.dim_text,
            );
        }
        painter.text(
            pos2(x + 22.0, y),
            Align2::LEFT_CENTER,
            &s.name,
            FontId::proportional(13.0),
            t.text,
        );
        let mut detail = s.detail();
        if s.default {
            detail = format!("default · {detail}");
        }
        painter.text(
            pos2(x + 22.0 + name_w + 24.0, y),
            Align2::LEFT_CENTER,
            detail,
            FontId::proportional(12.0),
            t.dim_text,
        );
    }
    if let Some(i) = chosen {
        let shell = p.shells[i].clone();
        let dir = p.dir.clone();
        app.terminal.picker = None;
        launch(app, &ctx, dir, &shell);
        if app.terminal.session.is_none() && matches!(shell.kind, crate::shells::Kind::External(_))
        {
            // it opened in Windows Terminal: nothing to show here
            app.terminal.open = false;
            app.tab().view.focus = true;
        } else {
            app.terminal.focus = true;
        }
        ctx.request_repaint();
    } else if cancel {
        app.terminal.picker = None;
        if app.terminal.session.is_none() {
            app.terminal.open = false;
            app.tab().view.focus = true;
        } else {
            app.terminal.focus = true;
        }
        ctx.request_repaint();
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The 16 ANSI colours, as VS Code's terminal has them.
fn ansi(i: u8, dark: bool) -> Color32 {
    const DARK: [u32; 16] = [
        0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5, 0x666666,
        0xF14C4C, 0x23D18B, 0xF5F543, 0x3B8EEA, 0xD670D6, 0x29B8DB, 0xFFFFFF,
    ];
    const LIGHT: [u32; 16] = [
        0x000000, 0xCD3131, 0x00BC00, 0x949800, 0x0451A5, 0xBC05BC, 0x0598BC, 0x555555, 0x666666,
        0xCD3131, 0x14CE14, 0xB5BA00, 0x0451A5, 0xBC05BC, 0x0598BC, 0xA5A5A5,
    ];
    let c = if dark { DARK } else { LIGHT }[i as usize & 15];
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

#[cfg(not(target_arch = "wasm32"))]
/// An xterm 256-colour index.
fn indexed(i: u8, dark: bool) -> Color32 {
    match i {
        0..=15 => ansi(i, dark),
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn colour(c: vt100::Color, default: Color32, dark: bool) -> Color32 {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(i) => indexed(i, dark),
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The bytes a key sends to the shell.
pub fn key_bytes(key: egui::Key, m: egui::Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    use egui::Key;
    let csi = |s: &str| Some(format!("\x1b[{s}").into_bytes());
    let cursor = |c: char| {
        // with Ctrl or Shift: xterm's modified arrows
        let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
        if modifier > 1 {
            Some(format!("\x1b[1;{modifier}{c}").into_bytes())
        } else if app_cursor {
            Some(format!("\x1bO{c}").into_bytes())
        } else {
            Some(format!("\x1b[{c}").into_bytes())
        }
    };
    if m.ctrl && !m.alt {
        // Ctrl+letter: the control character
        let name = key.name();
        if name.len() == 1 {
            let c = name.as_bytes()[0].to_ascii_uppercase();
            if c.is_ascii_uppercase() {
                return Some(vec![c - b'@']);
            }
        }
        match key {
            Key::OpenBracket => return Some(vec![0x1b]),
            Key::Backslash => return Some(vec![0x1c]),
            Key::CloseBracket => return Some(vec![0x1d]),
            Key::Space => return Some(vec![0]),
            _ => {}
        }
    }
    match key {
        Key::Enter => Some(b"\r".to_vec()),
        Key::Backspace => Some(if m.ctrl { vec![0x08] } else { vec![0x7f] }),
        Key::Tab if m.shift => csi("Z"),
        Key::Tab => Some(b"\t".to_vec()),
        Key::Escape => Some(vec![0x1b]),
        Key::ArrowUp => cursor('A'),
        Key::ArrowDown => cursor('B'),
        Key::ArrowRight => cursor('C'),
        Key::ArrowLeft => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Insert => csi("2~"),
        Key::Delete => csi("3~"),
        Key::PageUp => csi("5~"),
        Key::PageDown => csi("6~"),
        Key::F1 => Some(b"\x1bOP".to_vec()),
        Key::F2 => Some(b"\x1bOQ".to_vec()),
        Key::F3 => Some(b"\x1bOR".to_vec()),
        Key::F4 => Some(b"\x1bOS".to_vec()),
        Key::F5 => csi("15~"),
        Key::F6 => csi("17~"),
        Key::F7 => csi("18~"),
        Key::F8 => csi("19~"),
        Key::F9 => csi("20~"),
        Key::F10 => csi("21~"),
        Key::F11 => csi("23~"),
        Key::F12 => csi("24~"),
        _ => None,
    }
}

/// The terminal under the editor, while it is open.
pub fn ui(app: &mut App, ui: &mut Ui) {
    if !app.terminal.open || crate::platform::IS_WEB {
        return;
    }
    let t = app.theme;
    #[cfg(not(target_arch = "wasm32"))]
    if app
        .terminal
        .showing
        .is_some_and(|i| i >= app.terminal.tasks.len())
    {
        app.terminal.showing = None;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.terminal.session.is_none()
        && app.terminal.showing.is_none()
        && app.terminal.picker.is_none()
    {
        open_picker(app, None);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = &app.terminal.picker {
        // the dev container came up: its shell
        if waits(p) && !container_starting(p.dir.as_deref()) {
            let dir = p.dir.clone();
            open_picker(app, dir);
        }
    }
    let mut close = false;
    let mut restart = false;
    #[cfg(not(target_arch = "wasm32"))]
    let title = match app.terminal.showing.and_then(|i| app.terminal.tasks.get(i)) {
        Some(k) => format!("Task: {}", k.label),
        None if app.terminal.picker.is_some() => "Choose a shell".to_string(),
        None => app
            .terminal
            .session
            .as_ref()
            .map(|s| s.title())
            .unwrap_or_default(),
    };
    #[cfg(target_arch = "wasm32")]
    let title = String::new();
    let place = app.panels.dock.place(DOCK_KEY, crate::dock::Place::Bottom);
    let mut dock = std::mem::take(&mut app.panels.dock);
    dock.show(ui, DOCK_KEY, place, 220.0, t.bg, |ui, dock| {
        // caption: title, New, Copy, and the dock's own buttons
        let caption = dock.caption(ui, DOCK_KEY, &format!("Terminal - {title}"), place, &t);
        close = caption.close;
        let bar = caption.bar;
        let mut x = bar.right() - 2.0;
        let mut button = |ui: &mut Ui, label: &str, tip: &str| {
            let font = FontId::proportional(12.0);
            let g = ui.painter().layout_no_wrap(label.to_string(), font, t.text);
            let r = Rect::from_min_max(
                pos2(x - g.size().x - 10.0, bar.top() + 2.0),
                pos2(x, bar.bottom() - 2.0),
            );
            x = r.left() - 2.0;
            let resp = ui.interact(
                r,
                ui.scope_id().with(("terminal_btn", label)),
                Sense::click(),
            );
            crate::a11y::button(&resp, tip);
            ui.painter()
                .rect_filled(r, 2.0, if resp.hovered() { t.hot_bg } else { t.soft_bg });
            ui.painter().galley(
                pos2(r.left() + 5.0, r.center().y - g.size().y / 2.0),
                g,
                t.text,
            );
            resp.on_hover_text(tip).clicked()
        };
        if button(ui, "New", "Start another shell: choose one from the list") {
            restart = true;
        }
        if button(ui, "Copy", "Copy the text on screen") {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(s) = active(&app.terminal) {
                ui.ctx().copy_text(s.contents());
            }
        }
        // the task terminals, and the shell: a click shows one
        #[cfg(not(target_arch = "wasm32"))]
        if !app.terminal.tasks.is_empty() {
            let mut pick = None;
            let mut drop = None;
            for (i, k) in app.terminal.tasks.iter().enumerate().rev() {
                let mark = match k.exit {
                    None => "▶",
                    Some(0) => "✓",
                    Some(_) => "✗",
                };
                let shown = app.terminal.showing == Some(i);
                let label = if shown {
                    format!("[{mark} {}]", k.label)
                } else {
                    format!("{mark} {}", k.label)
                };
                let tip = match k.exit {
                    None => format!("{}\nRunning. Click to show", k.command),
                    Some(c) => format!(
                        "{}\nExited with code {c}. Click to show, again to close",
                        k.command
                    ),
                };
                if button(ui, &label, &tip) {
                    if shown && k.exit.is_some() {
                        drop = Some(i);
                    } else {
                        pick = Some(Some(i));
                    }
                }
            }
            let shell = if app.terminal.showing.is_none() {
                "[Shell]"
            } else {
                "Shell"
            };
            if button(ui, shell, "Show the shell") {
                pick = Some(None);
            }
            if let Some(i) = drop {
                app.terminal.tasks.remove(i);
                app.terminal.showing = None;
            } else if let Some(p) = pick {
                app.terminal.showing = p;
                if p.is_some() {
                    app.terminal.picker = None;
                }
                app.terminal.focus = true;
            }
        }
        let body = ui.available_rect_before_wrap();
        // the panel keeps its size
        ui.allocate_rect(body, Sense::hover());
        #[cfg(not(target_arch = "wasm32"))]
        if app.terminal.picker.is_some() && app.terminal.showing.is_none() {
            picker_ui(app, ui, body);
        } else {
            screen_ui(app, ui, body);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = body;
    });
    app.panels.dock = dock;
    if close {
        app.terminal.open = false;
        app.tab().view.focus = true;
    }
    if restart {
        #[cfg(not(target_arch = "wasm32"))]
        {
            open_picker(app, None);
        }
        app.terminal.focus = true;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn screen_ui(app: &mut App, ui: &mut Ui, body: Rect) {
    let t = app.theme;
    let dark = t.is_dark();
    let (fg, bg) = (t.text, t.ctrl_bg);
    let font = FontId::monospace(13.0);
    let (cw, rh) = ui.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
    let pad = 4.0;
    let cols = (((body.width() - 2.0 * pad) / cw).floor() as u16).max(2);
    let rows = (((body.height() - 2.0 * pad) / rh).floor() as u16).max(1);
    let id = focus_id();
    let resp = ui.interact(body, id, Sense::click_and_drag());
    if resp.clicked() || resp.drag_started() || std::mem::take(&mut app.terminal.focus) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
    }
    let is_task = app
        .terminal
        .showing
        .is_some_and(|i| i < app.terminal.tasks.len());
    let (session, scroll) = active_mut(&mut app.terminal);
    let Some(session) = session else {
        return;
    };
    session.resize(rows, cols);
    // the keys typed and text pasted
    if focused {
        let app_cursor = session.with_screen(|s| s.application_cursor());
        let bracketed = session.with_screen(|s| s.bracketed_paste());
        let events = ui.input(|i| i.events.clone());
        let mut typed = false;
        for ev in events {
            match ev {
                egui::Event::Text(text) => {
                    session.write(text.as_bytes());
                    typed = true;
                }
                egui::Event::Paste(text) => {
                    let text = text.replace("\r\n", "\r").replace('\n', "\r");
                    if bracketed {
                        session.write(b"\x1b[200~");
                        session.write(text.as_bytes());
                        session.write(b"\x1b[201~");
                    } else {
                        session.write(text.as_bytes());
                    }
                    typed = true;
                }
                // Ctrl+C and Ctrl+X reach egui as Copy and Cut
                egui::Event::Copy => {
                    session.write(&[0x03]);
                    typed = true;
                }
                egui::Event::Cut => {
                    session.write(&[0x18]);
                    typed = true;
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    // Shift+PageUp/PageDown scroll the history
                    if modifiers.shift && matches!(key, egui::Key::PageUp | egui::Key::PageDown) {
                        let page = rows as usize;
                        *scroll = if key == egui::Key::PageUp {
                            *scroll + page
                        } else {
                            scroll.saturating_sub(page)
                        };
                        continue;
                    }
                    if let Some(bytes) = key_bytes(key, modifiers, app_cursor) {
                        session.write(&bytes);
                        typed = true;
                    }
                }
                _ => {}
            }
        }
        if typed {
            *scroll = 0;
        }
    }
    // the mouse wheel scrolls the history
    if resp.hovered() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy != 0.0 {
            let lines = (dy / rh).round() as isize;
            *scroll = (*scroll as isize + lines).max(0) as usize;
        }
    }
    let scrolled = *scroll;
    let painter = ui.painter_at(body);
    painter.rect_filled(body, 0.0, bg);
    let origin = body.min + vec2(pad, pad);
    let shown = session.with_screen_mut(|screen| {
        screen.set_scrollback(scrolled);
        let shown = screen.scrollback();
        let (crow, ccol) = screen.cursor_position();
        let hide_cursor = screen.hide_cursor() || shown > 0;
        let (srows, scols) = screen.size();
        for r in 0..srows.get() {
            let y = origin.y + r as f32 * rh;
            let mut job = egui::text::LayoutJob::default();
            let mut c = 0;
            while c < scols.get() {
                let Some(cell) = screen.cell(r, c) else {
                    break;
                };
                if cell.is_wide_continuation() {
                    c += 1;
                    continue;
                }
                let mut f = colour(cell.fgcolor(), fg, dark);
                let mut b = colour(cell.bgcolor(), bg, dark);
                if cell.inverse() {
                    std::mem::swap(&mut f, &mut b);
                }
                if cell.bold() {
                    if let vt100::Color::Idx(i @ 0..=7) = cell.fgcolor() {
                        f = ansi(i + 8, dark);
                    }
                }
                if cell.dim() {
                    f = f.gamma_multiply(0.6);
                }
                let width = if cell.is_wide() { 2.0 } else { 1.0 };
                let x = origin.x + c as f32 * cw;
                if b != bg {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x, y), vec2(cw * width, rh)),
                        0.0,
                        b,
                    );
                }
                let text = if cell.has_contents() {
                    cell.contents()
                } else {
                    " "
                };
                job.append(
                    text,
                    0.0,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: f,
                        italics: cell.italic(),
                        underline: if cell.underline() {
                            Stroke::new(1.0, f)
                        } else {
                            Stroke::NONE
                        },
                        ..Default::default()
                    },
                );
                c += 1;
            }
            // each cell at its own column, whatever the font does with
            // characters it lacks
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            painter.galley(pos2(origin.x, y), galley, fg);
        }
        if !hide_cursor {
            let r = Rect::from_min_size(
                pos2(origin.x + ccol as f32 * cw, origin.y + crow as f32 * rh),
                vec2(cw, rh),
            );
            if focused {
                painter.rect_filled(r, 0.0, fg.gamma_multiply(0.6));
            } else {
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, fg), egui::StrokeKind::Inside);
            }
        }
        shown
    });
    *scroll = shown;
    // screen readers: the rows on screen, and the cursor in them
    if crate::a11y::enabled(ui.ctx()) {
        let (lines, cursor) = session.with_screen(|screen| {
            let (_, scols) = screen.size();
            let lines: Vec<String> = screen.rows(0, scols.get()).collect();
            let (r, c) = screen.cursor_position();
            let cursor = (!screen.hide_cursor() && shown == 0).then_some((r as usize, c as usize));
            (lines, cursor)
        });
        crate::a11y::read_only_text(
            ui,
            &resp,
            egui::Role::Terminal,
            "Terminal",
            &lines,
            cursor,
            origin,
            &font,
        );
    }
    if session.exited() {
        let ended = match session.exit_code() {
            Some(code) if is_task => {
                format!(
                    "The task ended with exit code {code}. Run > Rerun Last Task runs it again."
                )
            }
            _ => "The shell has ended. Press New to start another.".to_string(),
        };
        painter.text(
            body.right_bottom() - vec2(8.0, 6.0),
            Align2::RIGHT_BOTTOM,
            ended,
            FontId::proportional(12.0),
            t.dim_text,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Terminal, true, "Terminal"));
}

#[cfg(not(target_arch = "wasm32"))]
pub mod native {
    use portable_pty::{CommandBuilder, MasterPty, PtySize};
    use std::io::{Read, Write};
    use std::num::NonZeroU16;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    /// Answers the questions programs ask the terminal (where the cursor
    /// is), and keeps the title they set.
    #[derive(Default)]
    pub struct Replies {
        pending: Vec<u8>,
        title: String,
    }

    impl vt100::Callbacks for Replies {
        fn unhandled_csi(
            &mut self,
            screen: &mut vt100::Screen,
            i1: Option<u8>,
            _i2: Option<u8>,
            params: &[&[u16]],
            c: char,
        ) {
            // DSR: report the cursor position, or that all is well
            if c == 'n' && i1.is_none() {
                match params.first().and_then(|p| p.first()) {
                    Some(6) => {
                        let (r, col) = screen.cursor_position();
                        self.pending
                            .extend(format!("\x1b[{};{}R", r + 1, col + 1).into_bytes());
                    }
                    Some(5) => self.pending.extend(b"\x1b[0n"),
                    _ => {}
                }
            }
            // DA: a VT100 with advanced video
            if c == 'c' && i1.is_none() {
                self.pending.extend(b"\x1b[?1;2c");
            }
        }

        fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
            self.title = String::from_utf8_lossy(title).into_owned();
        }
    }

    type Parser = vt100::Parser<Replies>;

    pub struct Session {
        parser: Arc<Mutex<Parser>>,
        writer: Arc<Mutex<Box<dyn Write + Send>>>,
        master: Box<dyn MasterPty + Send>,
        child: Box<dyn portable_pty::Child + Send + Sync>,
        size: (u16, u16),
        exited: Arc<AtomicBool>,
        shell: String,
        /// The command that ends what runs in a container's terminal.
        hang_up: Option<Vec<String>>,
    }

    fn nz(v: u16) -> NonZeroU16 {
        NonZeroU16::new(v.max(1)).expect("not zero")
    }

    /// The user's shell: PowerShell on Windows, `$SHELL` elsewhere.
    fn shell() -> CommandBuilder {
        if cfg!(windows) {
            let mut c = CommandBuilder::new("powershell.exe");
            c.arg("-NoLogo");
            c
        } else {
            let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            CommandBuilder::new(sh)
        }
    }

    impl Session {
        /// A program (a task) in a terminal: `argv` in `dir` with `env`.
        pub fn start_program(
            ctx: &egui::Context,
            dir: Option<PathBuf>,
            rows: u16,
            cols: u16,
            mut argv: Vec<String>,
            env: Vec<(String, String)>,
        ) -> Result<Session, String> {
            if argv.is_empty() {
                return Err("no command".into());
            }
            let hang_up = nex_core::container::hang_up(&mut argv);
            let mut c = CommandBuilder::new(&argv[0]);
            c.args(&argv[1..]);
            for (k, v) in env {
                c.env(k, v);
            }
            let mut session = Session::spawn(ctx, dir, rows, cols, None, Some(c))?;
            session.hang_up = hang_up;
            Ok(session)
        }

        pub fn start(
            ctx: &egui::Context,
            dir: Option<PathBuf>,
            rows: u16,
            cols: u16,
            // a WSL shell: of this distro, or of the default one
            wsl: Option<Option<String>>,
        ) -> Result<Session, String> {
            Session::spawn(ctx, dir, rows, cols, wsl, None)
        }

        fn spawn(
            ctx: &egui::Context,
            dir: Option<PathBuf>,
            rows: u16,
            cols: u16,
            wsl: Option<Option<String>>,
            program: Option<CommandBuilder>,
        ) -> Result<Session, String> {
            let pty = portable_pty::native_pty_system();
            let size = PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            };
            let pair = pty.openpty(size).map_err(|e| e.to_string())?;
            let mut cmd = match (&wsl, program) {
                (_, Some(program)) => program,
                (Some(distro), None) => {
                    // wsl.exe [-d <distro>] --cd <folder>: the user's login
                    // shell there; --cd takes Windows and Linux paths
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
                    c
                }
                (None, None) => shell(),
            };
            let shell = match &wsl {
                Some(Some(d)) => format!("WSL: {d}"),
                Some(None) => "WSL".to_string(),
                None => cmd
                    .get_argv()
                    .first()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
            };
            cmd.env("TERM", "xterm-256color");
            cmd.env("COLORTERM", "truecolor");
            cmd.env("TERM_PROGRAM", "NotepadEX");
            if wsl.is_some() {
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
                cmd.env("WSLENV", list);
            }
            // wsl.exe is told the folder with --cd
            let dir = if wsl.is_some() { None } else { dir };
            let dir = dir.filter(|d| d.is_dir()).or_else(|| {
                std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                    .map(PathBuf::from)
            });
            if let Some(d) = dir {
                cmd.cwd(d);
            }
            let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
            drop(pair.slave);
            let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
            let writer = Arc::new(Mutex::new(
                pair.master.take_writer().map_err(|e| e.to_string())?,
            ));
            let parser = Arc::new(Mutex::new(vt100::Parser::new_with_callbacks(
                nz(rows),
                nz(cols),
                5000,
                Replies::default(),
            )));
            let exited = Arc::new(AtomicBool::new(false));
            {
                let parser = parser.clone();
                let writer = writer.clone();
                let exited = exited.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 16 * 1024];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let replies = {
                                    let mut p = parser.lock().expect("terminal");
                                    p.process(&buf[..n]);
                                    std::mem::take(&mut p.callbacks_mut().pending)
                                };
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
                parser,
                writer,
                master: pair.master,
                child,
                size: (rows, cols),
                exited,
                shell,
                hang_up: None,
            })
        }

        pub fn write(&mut self, bytes: &[u8]) {
            let mut w = self.writer.lock().expect("terminal");
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }

        pub fn resize(&mut self, rows: u16, cols: u16) {
            if self.size == (rows, cols) {
                return;
            }
            self.size = (rows, cols);
            let _ = self.master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
            self.parser
                .lock()
                .expect("terminal")
                .set_size(nz(rows), nz(cols));
        }

        pub fn with_screen<R>(&self, f: impl FnOnce(&vt100::Screen) -> R) -> R {
            f(self.parser.lock().expect("terminal").screen())
        }

        pub fn with_screen_mut<R>(&self, f: impl FnOnce(&mut vt100::Screen) -> R) -> R {
            f(self.parser.lock().expect("terminal").screen_mut())
        }

        /// The name the caption shows until the shell sets a title.
        pub fn set_name(&mut self, name: &str) {
            self.shell = name.to_string();
        }

        pub fn contents(&self) -> String {
            self.with_screen(|s| s.contents())
        }

        /// The title the shell set, else the shell's name.
        pub fn title(&self) -> String {
            let p = self.parser.lock().expect("terminal");
            let t = &p.callbacks().title;
            if t.is_empty() {
                self.shell.clone()
            } else {
                t.clone()
            }
        }

        pub fn exited(&self) -> bool {
            self.exited.load(Ordering::Relaxed)
        }

        /// The exit code, once the program ended.
        pub fn exit_code(&mut self) -> Option<i32> {
            match self.child.try_wait() {
                Ok(Some(status)) => Some(status.exit_code() as i32),
                _ => None,
            }
        }

        pub fn kill(&mut self) {
            if let Some(argv) = self.hang_up.take().filter(|_| !self.exited()) {
                nex_core::container::launch(&argv);
            }
            let _ = self.child.kill();
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            self.kill();
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let none = egui::Modifiers::NONE;
        assert_eq!(
            key_bytes(egui::Key::Enter, none, false),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            key_bytes(egui::Key::ArrowUp, none, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            key_bytes(egui::Key::ArrowUp, none, true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            key_bytes(egui::Key::C, egui::Modifiers::CTRL, false),
            Some(vec![3])
        );
        assert_eq!(
            key_bytes(egui::Key::ArrowLeft, egui::Modifiers::CTRL, false),
            Some(b"\x1b[1;5D".to_vec())
        );
        assert_eq!(indexed(196, true), Color32::from_rgb(255, 0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn shell_echoes() {
        let ctx = egui::Context::default();
        let mut s = native::Session::start(&ctx, None, 24, 80, None).expect("a shell");
        s.write(b"echo nex-$((40+2))\r");
        let mut seen = false;
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if s.contents().contains("nex-42") {
                seen = true;
                break;
            }
        }
        assert!(seen, "{}", s.contents());
    }
}
