//! The terminal panel: shells in tabs and split panes, the terminals of
//! tasks, and the commands of View > Terminal.

use super::layout::{neighbour, Node, BAR};
use super::screen::Screen;
use super::session::{Session, Size};
use super::view::{Act, Pane};
use super::*;
use crate::app::App;
use crate::settings_json::DefaultShell;
use crate::shells::{Kind, Shell};
use egui::{pos2, Align2, FontId, Rect, Sense, Stroke, Ui};
use nex_core::ssh::Server;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The terminal's name in the docking manager.
const DOCK_KEY: &str = "terminal";

/// A tab of shells: one, or several in split panes.
#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub tree: Node,
    /// The one typed in.
    pub active: u64,
}

#[derive(Default)]
pub struct Terminal {
    /// Shown under the editor.
    pub open: bool,
    /// Give it the keyboard on the next frame.
    focus: bool,
    /// It came back with the workspace: the list of shells is shown without
    /// taking the keyboard.
    came_back: bool,
    /// The shells, by their ids.
    pub(crate) panes: BTreeMap<u64, Pane>,
    pub(super) tabs: Vec<Tab>,
    /// The tab shown.
    pub(super) tab: usize,
    next_id: u64,
    /// The size a new terminal starts with: that of the last one shown.
    size: Size,
    /// Tasks run in terminals of their own (crate::tasks), the latest
    /// last.
    tasks: Vec<TaskTerminal>,
    next_task: u64,
    /// The task terminal shown, else the shells.
    showing: Option<usize>,
    /// The list of shells a new terminal offers, while it is shown.
    picker: Option<Picker>,
    /// The shell picked last: the list offers it first next time, and
    /// Run Selection starts it.
    last: Option<Shell>,
    pub(super) store: super::saved::Store,
    /// The shell that others see (crate::collab), and what the caption says
    /// of it.
    pub shared: Option<(u64, String)>,
}

/// Choose a shell: the shells of the machine (crate::shells), one picked
/// with the arrow keys and Enter, a digit or a click.
struct Picker {
    shells: Vec<Shell>,
    sel: usize,
    /// The folder the shell starts in.
    dir: Option<PathBuf>,
    asks: Asks,
}

/// What a pick from the list decides.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asks {
    /// The shell of this terminal.
    Shell,
    /// The shell of every new terminal, and it starts: nobody chose yet.
    First,
    /// The shell of every new terminal (Choose Default Shell).
    Default,
}

/// The last line of the list, when it asks for the default shell.
const ALWAYS_ASK: &str = "Always ask me";
/// Preferences: nothing is chosen yet.
const ASK_ONCE: &str = "Ask at the next terminal";

impl Picker {
    /// It only says that a dev container is starting.
    fn waits(&self) -> bool {
        matches!(&self.shells[..], [s] if s.kind == Kind::Program(Vec::new()))
    }
}

/// A task running, or run, in a terminal of its own.
struct TaskTerminal {
    id: u64,
    label: String,
    /// The command line, shown in the caption's tooltip.
    command: String,
    pane: Pane,
    /// Its exit code once it ended.
    exit: Option<i32>,
    /// Close it when it ends: always, or when it succeeded.
    hide: crate::tasks::Hide,
}

/// Where a new shell goes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    /// A tab of its own.
    Tab,
    /// Beside the one typed in, or under it.
    Split { beside: bool },
    /// In place of one that ended.
    Instead(u64),
}

impl Terminal {
    /// The terminal typed in: the task's shown, else the active shell.
    fn active(&mut self) -> Option<&mut Pane> {
        if let Some(i) = self.showing.filter(|&i| i < self.tasks.len()) {
            return Some(&mut self.tasks[i].pane);
        }
        let id = self.tabs.get(self.tab)?.active;
        self.panes.get_mut(&id)
    }

    /// Shell `id`, while it runs.
    pub fn running(&mut self, id: u64) -> Option<&mut Pane> {
        let pane = self.panes.get_mut(&id)?;
        (!pane.session.exited()).then_some(pane)
    }

    /// There is a terminal, or a task's output, to close.
    pub fn can_close(&self) -> bool {
        self.open && (self.showing.is_some() || !self.panes.is_empty())
    }

    /// The active shell, and where it is in the panes.
    fn active_shell(&mut self) -> Option<(u64, &mut Pane)> {
        let id = self.tabs.get(self.tab)?.active;
        self.panes.get_mut(&id).map(|p| (id, p))
    }

    /// Puts a shell in its place, shown.
    fn add(&mut self, pane: Pane, place: Place) {
        self.showing = None;
        self.picker = None;
        if let Place::Instead(id) = place {
            if let Some(p) = self.panes.get_mut(&id) {
                *p = pane;
                return;
            }
        }
        self.next_id += 1;
        let id = self.next_id;
        self.panes.insert(id, pane);
        if let (Place::Split { beside }, Some(tab)) = (place, self.tabs.get_mut(self.tab)) {
            if tab.tree.split(tab.active, id, beside) {
                tab.active = id;
                return;
            }
        }
        self.tabs.push(Tab {
            tree: Node::Pane(id),
            active: id,
        });
        self.tab = self.tabs.len() - 1;
    }

    /// Closes a shell; the one next to it is typed in then.
    fn close(&mut self, id: u64) {
        self.panes.remove(&id);
        let Some(i) = self.tabs.iter().position(|t| t.tree.panes().contains(&id)) else {
            return;
        };
        let before = self.tabs[i].tree.panes();
        let at = before.iter().position(|p| *p == id).unwrap_or(0);
        match self.tabs[i].tree.clone().without(id) {
            Some(tree) => {
                let left = tree.panes();
                let tab = &mut self.tabs[i];
                tab.tree = tree;
                if tab.active == id {
                    tab.active = left[at.saturating_sub(1).min(left.len() - 1)];
                }
            }
            None => {
                self.tabs.remove(i);
                if self.tab > i || self.tab >= self.tabs.len() {
                    self.tab = self.tab.saturating_sub(1);
                }
            }
        }
    }

    /// The terminals that came back with the session, and the tab shown.
    pub(super) fn restore(&mut self, panes: Vec<(u64, Pane)>, tabs: Vec<Tab>, tab: usize) {
        self.next_id = panes.iter().map(|p| p.0).max().unwrap_or(0);
        self.panes = panes.into_iter().collect();
        self.tab = tab.min(tabs.len().saturating_sub(1));
        self.tabs = tabs;
    }
}

// ----- tasks -----------------------------------------------------------------

/// Starts a task in a terminal of its own: `argv` in `cwd` with `env`,
/// restricted to `limits` when there are some (crate::restricted), which
/// `argv` sees to itself when it runs on `server`.
/// A finished terminal of the same label is reused unless `new_terminal`;
/// one still running is shown again unless `concurrent`. Returns its id,
/// and whether it was started now.
#[allow(clippy::too_many_arguments)]
pub fn spawn_task(
    app: &mut App,
    ctx: &egui::Context,
    label: &str,
    command: &str,
    argv: Vec<String>,
    cwd: Option<PathBuf>,
    env: Vec<(String, String)>,
    limits: Option<nex_fence::Limits>,
    server: Option<Server>,
    reveal: crate::tasks::Reveal,
    hide: crate::tasks::Hide,
    new_terminal: bool,
    concurrent: bool,
) -> Result<(u64, bool), String> {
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
            return Ok((t.tasks[i].id, false));
        }
    }
    let here = limits.as_ref().filter(|_| server.is_none());
    let mut session = Session::program(ctx, cwd, t.size, &argv, &env, here)?;
    if let (Some(server), Some(limits)) = (server, limits) {
        session.restricted_on(server, limits);
    }
    t.next_task += 1;
    let id = t.next_task;
    let task = TaskTerminal {
        id,
        label: label.to_string(),
        command: command.to_string(),
        pane: Pane::new(session, None),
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
    Ok((id, true))
}

/// The screen of task terminal `id`, for what reads its output.
pub fn task_screen(app: &App, id: u64) -> Option<Arc<Mutex<Screen>>> {
    let k = app.terminal.tasks.iter().find(|k| k.id == id)?;
    Some(k.pane.session.shared())
}

/// The process of task terminal `id`, while it runs.
pub fn task_process(app: &App, id: u64) -> Option<u32> {
    let k = app.terminal.tasks.iter().find(|k| k.id == id)?;
    k.exit.is_none().then(|| k.pane.session.process_id())?
}

/// Stops task terminal `id`: with Ctrl+C, so that it can still write what
/// it has, or at once when `now`.
pub fn stop_task_of(app: &mut App, id: u64, now: bool) {
    if let Some(k) = app.terminal.tasks.iter_mut().find(|k| k.id == id) {
        match now {
            true => k.pane.session.kill(),
            false => k.pane.session.write(b"\x03"),
        }
    }
}

/// Notes the tasks that ended, and closes those that hide when they do.
/// Returns the ids, labels and exit codes of those that ended this frame.
pub fn poll_tasks(app: &mut App) -> Vec<(u64, String, i32)> {
    use crate::tasks::Hide;
    let mut ended = Vec::new();
    let t = &mut app.terminal;
    for k in &mut t.tasks {
        if k.exit.is_none() {
            if let Some(code) = k.pane.session.exit_code() {
                k.exit = Some(code);
                ended.push((k.id, k.label.clone(), code));
            }
        }
    }
    let shown = t.showing.and_then(|i| t.tasks.get(i)).map(|k| k.id);
    t.tasks.retain(|k| {
        !matches!(
            (k.exit, k.hide),
            (Some(_), Hide::Always) | (Some(0), Hide::OnSuccess)
        )
    });
    t.showing = shown.and_then(|id| t.tasks.iter().position(|k| k.id == id));
    ended
}

/// Closes the panel when neither a shell nor a task's output is in it.
pub fn close_if_empty(app: &mut App) {
    let t = &mut app.terminal;
    if t.panes.is_empty() && t.showing.is_none() {
        t.open = false;
        t.picker = None;
    }
}

/// The tasks running now (label), for the Run menu.
pub fn running_tasks(app: &App) -> Vec<String> {
    app.terminal
        .tasks
        .iter()
        .filter(|k| k.exit.is_none())
        .map(|k| k.label.clone())
        .collect()
}

/// What the task terminals show.
#[cfg(test)]
pub fn task_text(app: &App) -> String {
    let tasks = app.terminal.tasks.iter();
    tasks
        .map(|k| k.pane.session.screen().vt().contents())
        .collect()
}

/// Starts the shell `argv` in `dir`, shown, and gives its screen.
#[cfg(test)]
pub fn start_shell(
    app: &mut App,
    ctx: &egui::Context,
    dir: PathBuf,
    argv: &[&str],
) -> Arc<Mutex<Screen>> {
    try_shell(app, ctx, dir, argv);
    app.terminal.active().unwrap().session.shared()
}

/// Starts it unless it can't: the message says why.
#[cfg(test)]
pub fn try_shell(app: &mut App, ctx: &egui::Context, dir: PathBuf, argv: &[&str]) {
    let shell = Shell {
        name: argv[0].into(),
        kind: Kind::Program(argv.iter().map(|a| a.to_string()).collect()),
        default: false,
    };
    launch(app, ctx, Some(dir), &shell, Place::Tab, None);
    app.terminal.open = true;
}

/// Types `text` in the terminal shown.
#[cfg(test)]
pub fn type_there(app: &mut App, text: &str) {
    let pane = app.terminal.active().unwrap();
    pane.used = true;
    pane.session.write(text.as_bytes());
}

/// The shells that run and go on without NotepadEX, by their hosts.
#[cfg(test)]
pub fn shells(app: &mut App) -> Vec<String> {
    let panes = app.terminal.panes.values_mut();
    let running = panes.filter_map(|p| match p.session.exited() {
        true => None,
        false => Some(p.session.kept()?.to_owned()),
    });
    running.collect()
}

/// Whether a terminal has the shell of `host`, also one that has ended.
#[cfg(test)]
pub fn has_shell(app: &App, host: &str) -> bool {
    let mut panes = app.terminal.panes.values();
    panes.any(|p| p.session.kept() == Some(host))
}

/// The one of them that is typed in.
#[cfg(test)]
pub fn shown_shell(app: &mut App) -> Option<String> {
    let (_, pane) = app.terminal.active_shell()?;
    (!pane.session.exited()).then(|| pane.session.kept().map(str::to_owned))?
}

/// Types `text` into the shell of `host`.
#[cfg(test)]
pub fn type_into(app: &mut App, host: &str, text: &str) {
    let mut panes = app.terminal.panes.values_mut();
    if let Some(p) = panes.find(|p| p.session.kept() == Some(host)) {
        p.session.write(text.as_bytes());
    }
}

/// The terminal shown: its text, the rows above the screen too.
#[cfg(test)]
pub fn shown_text(app: &mut App) -> String {
    let pane = app.terminal.active();
    pane.map_or(String::new(), |p| {
        let mut s = p.session.screen();
        let above = s.saved(1000).unwrap_or_default();
        format!("{above}\n{}", s.vt().contents())
    })
}

#[cfg(test)]
pub fn shown_size(app: &mut App) -> Size {
    app.terminal.active().unwrap().session.size()
}

#[cfg(test)]
pub fn shown_restricted(app: &mut App) -> bool {
    app.terminal.active().unwrap().session.is_restricted()
}

/// Stops the running task terminal shown (or the last one running).
pub fn stop_task(app: &mut App) -> bool {
    let t = &mut app.terminal;
    let i = t
        .showing
        .filter(|&i| t.tasks.get(i).is_some_and(|k| k.exit.is_none()))
        .or_else(|| t.tasks.iter().rposition(|k| k.exit.is_none()));
    match i {
        Some(i) => {
            t.tasks[i].pane.session.kill();
            true
        }
        None => false,
    }
}

// ----- commands --------------------------------------------------------------

/// Runs a command of [`MENU`].
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    // the shells of the last session come first
    if id != CMD_TERMINAL {
        super::saved::bring_back(app, ctx);
    }
    match id {
        CMD_TERMINAL => {
            // shells that ended while it was hidden do not close it again
            close_ended(app, ctx);
            app.terminal.open = !app.terminal.open;
            app.terminal.focus = app.terminal.open;
            if !app.terminal.open {
                app.tab().view.focus = true;
            }
        }
        CMD_TERMINAL_NEW => new_terminal(app, ctx, None),
        CMD_TERMINAL_CHOOSE => open_picker(app, None, Asks::Shell),
        CMD_TERMINAL_DEFAULT => open_picker(app, None, Asks::Default),
        CMD_TERMINAL_HERE => {
            let dir = app
                .tab()
                .doc
                .path
                .as_deref()
                .and_then(|p| p.parent())
                .map(Into::into);
            new_terminal(app, ctx, dir);
        }
        CMD_TERMINAL_SPLIT_RIGHT => split(app, ctx, true),
        CMD_TERMINAL_SPLIT_DOWN => split(app, ctx, false),
        CMD_TERMINAL_CLOSE => {
            if let Some(i) = app.terminal.showing.take() {
                if i < app.terminal.tasks.len() {
                    app.terminal.tasks.remove(i);
                }
                app.terminal.focus = true;
            } else if let Some(id) = app.terminal.active_shell().map(|p| p.0) {
                close(app, id);
            }
        }
        CMD_TERMINAL_FIND
        | CMD_TERMINAL_PREV_COMMAND
        | CMD_TERMINAL_NEXT_COMMAND
        | CMD_TERMINAL_COPY_OUTPUT => {
            let Some(pane) = app.terminal.active() else {
                app.notify(ctx, "No terminal is open");
                return;
            };
            let mut say = None;
            match id {
                CMD_TERMINAL_FIND => pane.open_find(ctx),
                CMD_TERMINAL_COPY_OUTPUT => match pane.last_output() {
                    Some(text) => {
                        ctx.copy_text(text);
                        say = Some("The last command's output is copied");
                    }
                    None => say = Some("No command has ended in this terminal"),
                },
                _ => {
                    if !pane.step_command(id == CMD_TERMINAL_NEXT_COMMAND) {
                        say = Some("No more commands are marked in this terminal");
                    }
                }
            }
            app.terminal.open = true;
            if let Some(text) = say {
                app.notify(ctx, text);
            }
        }
        _ if id == CMD_TERMINAL_WSL
            || (CMD_TERMINAL_WSL_DISTRO..CMD_TERMINAL_WSL_DISTRO + MAX_DISTROS).contains(&id) =>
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
            let shell = Shell {
                name: match &distro {
                    Some(d) => format!("WSL: {d}"),
                    None => "WSL".into(),
                },
                kind: Kind::Wsl(distro),
                default: false,
            };
            let last = app.terminal.last.clone();
            launch(app, ctx, dir, &shell, Place::Tab, None);
            app.terminal.last = last;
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
            app.terminal.showing = None;
            let place = match app.terminal.active_shell() {
                None => Some(Place::Tab),
                Some((id, p)) => p.session.exited().then_some(Place::Instead(id)),
            };
            if let Some(place) = place {
                start(app, ctx, None, place);
            }
            if let Some((_, p)) = app.terminal.active_shell() {
                let text = text.replace("\r\n", "\r").replace('\n', "\r");
                p.session.write(text.trim_end_matches('\r').as_bytes());
                p.session.write(b"\r");
                p.used = true;
            }
        }
        _ => {}
    }
}

/// A new shell in folder `dir`, shown.
pub fn open_in(app: &mut App, ctx: &egui::Context, dir: PathBuf) {
    super::saved::bring_back(app, ctx);
    new_terminal(app, ctx, Some(dir));
}

/// A new terminal: with the default shell, or with the list of shells when
/// there is none, or the user wants to be asked.
fn new_terminal(app: &mut App, ctx: &egui::Context, dir: Option<PathBuf>) {
    let asks = match crate::settings_json::terminal().shell {
        DefaultShell::Unset => Asks::First,
        DefaultShell::Ask => Asks::Shell,
        DefaultShell::Named(_) => {
            let dir = dir.or_else(|| start_dir(app));
            let shell = if container_starting(dir.as_deref()) {
                None
            } else {
                shell_of(dir.as_deref()).or_else(default_shell)
            };
            match shell {
                Some(shell) => start_or_list(app, ctx, dir, &shell),
                // it is not on this computer (any more)
                None => open_picker(app, dir, Asks::Shell),
            }
            return;
        }
    };
    open_picker(app, dir, asks);
}

/// Starts `shell` in a tab of its own; the list shows when it does not start.
fn start_or_list(app: &mut App, ctx: &egui::Context, dir: Option<PathBuf>, shell: &Shell) {
    let before = app.terminal.next_id;
    let external = matches!(shell.kind, Kind::External(_));
    launch(app, ctx, dir.clone(), shell, Place::Tab, None);
    if app.terminal.next_id != before {
        app.terminal.open = true;
        app.terminal.focus = true;
    } else if !external {
        open_picker(app, dir, Asks::Shell);
    } else if app.terminal.tabs.is_empty() {
        // it opened in Windows Terminal: nothing to show here
        app.terminal.open = false;
        app.tab().view.focus = true;
    }
}

/// The shell of Preferences > MISC. > Default shell, when it is here.
fn default_shell() -> Option<Shell> {
    match crate::settings_json::terminal().shell {
        DefaultShell::Named(name) => {
            let mut list = crate::shells::detect().into_iter();
            list.find(|s| s.name.eq_ignore_ascii_case(&name))
        }
        _ => None,
    }
}

/// The list of Preferences > MISC. > Default shell.
pub const SHELL_COMBO: &str = "IDC_COMBO_TERMINALSHELL";

/// The shells of this computer, by name, and the one that is set although it
/// is not there.
fn shell_names() -> Vec<String> {
    // looked for once in a while: it reads files, and the registry
    const EVERY: Duration = Duration::from_secs(5);
    thread_local! {
        static NAMES: RefCell<Option<(Instant, Vec<String>)>> = const { RefCell::new(None) };
    }
    let mut names = NAMES.with(|n| {
        let mut n = n.borrow_mut();
        if n.as_ref().is_none_or(|(at, _)| at.elapsed() > EVERY) {
            let list = crate::shells::detect().into_iter().map(|s| s.name);
            *n = Some((Instant::now(), list.collect()));
        }
        n.as_ref().map(|n| n.1.clone()).unwrap_or_default()
    });
    if let DefaultShell::Named(n) = crate::settings_json::terminal().shell {
        if !names.iter().any(|s| s.eq_ignore_ascii_case(&n)) {
            names.push(n);
        }
    }
    names
}

/// What `terminal.shell` can be, and how Preferences calls it.
pub fn shell_choices() -> Vec<(String, String)> {
    let first = [("", ASK_ONCE), ("ask", ALWAYS_ASK)].map(|(v, n)| (v.into(), n.into()));
    let named = shell_names().into_iter().map(|n| (n.clone(), n));
    first.into_iter().chain(named).collect()
}

/// Fills the list of the default shell, and shows the one chosen.
pub fn sync_prefs(page: &mut crate::dialog::DialogState) {
    let names = shell_names();
    let selected = match crate::settings_json::terminal().shell {
        DefaultShell::Unset => 0,
        DefaultShell::Ask => 1,
        DefaultShell::Named(n) => {
            2 + names
                .iter()
                .position(|s| s.eq_ignore_ascii_case(&n))
                .unwrap_or(0)
        }
    };
    let first = [ASK_ONCE, ALWAYS_ASK].map(String::from);
    let items = first.into_iter().chain(names).collect();
    page.items.insert(SHELL_COMBO.into(), items);
    page.selected.insert(SHELL_COMBO.into(), selected);
}

pub fn prefs_events(app: &mut App, ctx: &egui::Context, events: &crate::dialog::DialogEvents) {
    if events.changed.as_deref() != Some(SHELL_COMBO) {
        return;
    }
    let page = app.dialogs.preference_page("MISC.");
    let i = page.selected.get(SHELL_COMBO).copied().unwrap_or(0);
    let name = page.items.get(SHELL_COMBO).and_then(|l| l.get(i));
    let shell = match (i, name) {
        (0, _) | (_, None) => DefaultShell::Unset,
        (1, _) => DefaultShell::Ask,
        (_, Some(name)) => DefaultShell::Named(name.clone()),
    };
    set_default(app, ctx, shell);
}

/// Keeps the choice of the shell that new terminals start.
pub fn set_default(app: &mut App, ctx: &egui::Context, shell: DefaultShell) {
    let said = match &shell {
        DefaultShell::Named(n) => {
            format!("New terminals start {n}. View > Terminal > Choose Default Shell changes it")
        }
        DefaultShell::Ask => "New terminals ask which shell to start".to_string(),
        DefaultShell::Unset => "The next terminal asks for the default shell".to_string(),
    };
    let value = shell.value();
    match crate::settings_json::change(&[(vec!["terminal", "shell"], value)]) {
        Ok(()) => app.notify(ctx, said),
        Err(e) => app.notify(ctx, format!("The default shell was not saved: {e}")),
    }
}

/// Starts a shell to share with others (crate::collab), in `dir` or where
/// new ones start, and shows it. When it is `limited`, that folder is all of
/// the user's files that it opens. Returns its id; `None` when the user was
/// told already why it did not start.
pub fn open_shared(
    app: &mut App,
    ctx: &egui::Context,
    dir: Option<PathBuf>,
    limited: bool,
) -> Result<Option<u64>, String> {
    super::saved::bring_back(app, ctx);
    let before = app.terminal.next_id;
    if limited {
        let pane = limited_shared(app, ctx, dir)?;
        app.terminal.add(pane, Place::Tab);
    } else {
        start(app, ctx, dir, Place::Tab);
    }
    if app.terminal.next_id == before {
        return Ok(None);
    }
    app.terminal.open = true;
    app.terminal.focus = true;
    Ok(Some(app.terminal.next_id))
}

/// A shell for others, limited to `folder`. It never starts without the
/// limits.
fn limited_shared(
    app: &mut App,
    ctx: &egui::Context,
    folder: Option<PathBuf>,
) -> Result<Pane, String> {
    if container_starting(folder.as_deref()) {
        return Err(CONTAINER_STARTING.into());
    }
    // (without a folder it has a home folder on this computer)
    let here = |s: &Shell| matches!(s.kind, Kind::Program(_));
    let shell = shell_for(app, folder.as_deref());
    let shell = if folder.is_some() || here(&shell) {
        shell
    } else {
        let list = crate::shells::detect();
        let found = list.iter().find(|s| s.default && here(s));
        let found = found.or_else(|| list.iter().find(|s| here(s)));
        found.cloned().ok_or("There is no shell for it.")?
    };
    let size = app.terminal.size;
    let server = folder.as_deref().and_then(|d| server_of(&shell, d));
    let session = if let (Some(server), Some(d)) = (server, &folder) {
        let limits = crate::restricted::limits_shared(Some(d), Some(&server), &[])?;
        let mut s = session_there(app, ctx, d, &shell, server, limits, size, None)?;
        if is_remote(&shell) {
            s.opened_for(d.clone());
        }
        s
    } else {
        let env = folder.as_deref().map(|d| toolchain(app, d));
        let env = env.unwrap_or_default();
        let limits = crate::restricted::limits_shared(folder.as_deref(), None, &env)?;
        let dir = match (folder, &limits.guest) {
            (None, Some(g)) => Some(g.make_home()?),
            (d, _) => d,
        };
        let keep = super::keep::of(app, &shell);
        let keep = keep.as_ref();
        Session::shell(
            ctx,
            dir,
            size,
            &shell,
            &env,
            true,
            Some(&limits),
            None,
            keep,
        )?
    };
    Ok(Pane::new(session, Some(shell)))
}

/// The folder a new shell starts in: the active document's, else the first
/// folder of Folder as Workspace, else the home folder.
fn start_dir(app: &App) -> Option<PathBuf> {
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    crate::git::current_root(app)
        .or_else(|| app.panels.folders.first().cloned())
        .or_else(|| tab.doc.path.as_deref()?.parent().map(Into::into))
}

/// The shell of a folder on a server: the user's login shell there, over
/// `ssh` with a terminal, in that folder (crate::remote). `ssh` asks for a
/// password in the terminal itself when it needs one.
fn remote_shell(dir: &std::path::Path) -> Option<Shell> {
    let (server, path) = nex_core::ssh::locate(dir)?;
    let container = server.is_container();
    let script = format!(
        "cd {} 2>/dev/null; exec \"${{SHELL:-/bin/sh}}\"{}",
        nex_core::ssh::quote(&path),
        // a container's commands have the login shell's environment
        if container { "" } else { " -l" }
    );
    Some(Shell {
        name: if container {
            format!("{CONTAINER}{}", server.host)
        } else {
            format!("{SSH}{server}")
        },
        kind: Kind::Program(remote_argv(&server, &script)),
        default: false,
    })
}

/// What the names of the shells of servers and of dev containers start
/// with.
const SSH: &str = "SSH: ";
const CONTAINER: &str = "Dev Container: ";

/// Whether `shell` runs on a server or in a dev container.
pub(super) fn is_remote(shell: &Shell) -> bool {
    shell.name.starts_with(SSH) || in_container(shell)
}

pub(super) fn in_container(shell: &Shell) -> bool {
    shell.name.starts_with(CONTAINER)
}

/// The program that runs `script` on `server` in a terminal.
pub fn remote_argv(server: &nex_core::ssh::Server, script: &str) -> Vec<String> {
    let mut argv = vec![nex_core::ssh::program(server)
        .to_string_lossy()
        .into_owned()];
    argv.extend(nex_core::ssh::args(server, script, true));
    argv
}

/// Whether `dir` is in a dev container that is not up yet: a shell there
/// would hold the window until it is.
pub fn container_starting(dir: Option<&std::path::Path>) -> bool {
    dir.and_then(nex_core::ssh::locate)
        .is_some_and(|(s, _)| s.is_container() && nex_core::container::cached(&s).is_none())
}

pub const CONTAINER_STARTING: &str = "Waiting for the dev container to start...";

/// Shows the list of shells; the one picked starts in `dir` (else
/// [`start_dir`]). The distro of a folder inside WSL comes first, then
/// the shell picked last, then the default one.
fn open_picker(app: &mut App, dir: Option<PathBuf>, asks: Asks) {
    let mut shells = crate::shells::detect();
    let dir = dir.or_else(|| start_dir(app));
    app.terminal.showing = None;
    app.terminal.open = true;
    app.terminal.focus = true;
    if container_starting(dir.as_deref()) {
        // a line that says so, in the list's place until it is up
        app.terminal.picker = Some(Picker {
            shells: vec![Shell {
                name: CONTAINER_STARTING.into(),
                kind: Kind::Program(Vec::new()),
                default: false,
            }],
            sel: 0,
            dir,
            asks: Asks::Shell,
        });
        return;
    }
    // a folder on a server: its shell there comes first
    let remote = dir.as_deref().and_then(remote_shell);
    if let Some(remote) = remote.filter(|_| asks != Asks::Default) {
        shells.insert(0, remote);
        app.terminal.picker = Some(Picker {
            shells,
            sel: 0,
            dir,
            asks: Asks::Shell,
        });
        return;
    }
    let distro = dir
        .as_deref()
        .and_then(nex_core::wsl::locate)
        .map(|(d, _)| d.name);
    let sel = default_shell()
        .filter(|_| asks == Asks::Default)
        .and_then(|d| shells.iter().position(|s| s.name == d.name))
        .or_else(|| {
            let d = distro?;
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
    if asks != Asks::Shell {
        shells.push(Shell {
            name: ALWAYS_ASK.into(),
            kind: Kind::Program(Vec::new()),
            default: false,
        });
    }
    app.terminal.picker = Some(Picker {
        shells,
        sel,
        dir,
        asks,
    });
}

/// A shell started without asking (Run Selection): the distro's in a
/// folder inside WSL, else the one picked last, else the default one.
fn start(app: &mut App, ctx: &egui::Context, dir: Option<PathBuf>, place: Place) {
    let dir = dir.or_else(|| start_dir(app));
    if container_starting(dir.as_deref()) {
        app.notify(ctx, CONTAINER_STARTING);
        return;
    }
    let shell = shell_for(app, dir.as_deref());
    launch(app, ctx, dir, &shell, place, None);
}

/// The shell a folder on a server or inside WSL has, whatever the default.
fn shell_of(dir: Option<&std::path::Path>) -> Option<Shell> {
    let dir = dir?;
    remote_shell(dir).or_else(|| {
        let (d, _) = nex_core::wsl::locate(dir)?;
        Some(Shell {
            name: format!("WSL: {}", d.name),
            kind: Kind::Wsl(Some(d.name)),
            default: false,
        })
    })
}

/// The shell that is started in `dir` without asking.
fn shell_for(app: &App, dir: Option<&std::path::Path>) -> Shell {
    let here = |s: &Shell| !matches!(s.kind, Kind::External(_));
    shell_of(dir)
        .or_else(|| default_shell().filter(here))
        .or_else(|| app.terminal.last.clone())
        .unwrap_or_else(|| {
            let list = crate::shells::detect();
            list.iter()
                .find(|s| s.default && here(s))
                .or_else(|| list.iter().find(|s| here(s)))
                .cloned()
                .unwrap_or_else(|| list[0].clone())
        })
}

/// Starts `shell` in `dir`; one that runs in Windows Terminal opens there.
/// `before` is what an earlier shell left on the screen.
fn launch(
    app: &mut App,
    ctx: &egui::Context,
    dir: Option<PathBuf>,
    shell: &Shell,
    place: Place,
    before: Option<&str>,
) {
    if shell.kind == Kind::Program(Vec::new()) {
        // the dev container is starting: the list stays
        open_picker(app, dir, Asks::Shell);
        return;
    }
    if let Kind::External(argv) = &shell.kind {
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
    let size = app.terminal.size;
    match new_pane(app, ctx, dir, shell, size, before) {
        Ok(pane) => {
            app.terminal.add(pane, place);
            // a server's shell is offered by its folder, not remembered
            if !is_remote(shell) {
                app.terminal.last = Some(shell.clone());
            }
        }
        Err(e) => app.notify(ctx, format!("{} could not start: {e}", shell.name)),
    }
}

/// The server that `shell` runs on when it is started in `dir`: a distro of
/// WSL too, also for a folder of Windows.
fn server_of(shell: &Shell, dir: &std::path::Path) -> Option<Server> {
    match &shell.kind {
        Kind::Wsl(distro) => {
            let name = distro
                .clone()
                .or_else(|| nex_core::wsl::distros().into_iter().next())?;
            Some(Server::wsl(&nex_core::wsl::Distro::new(&name)))
        }
        _ if is_remote(shell) => nex_core::ssh::locate(dir).map(|(server, _)| server),
        _ => None,
    }
}

/// What a shell that still runs was opened with: its folder on a server, and
/// the limits it has there.
pub(super) fn found_again(
    session: &mut Session,
    shell: &Shell,
    dir: Option<PathBuf>,
    limits: Option<nex_fence::Limits>,
) {
    let Some(dir) = dir else { return };
    if let (Some(limits), Some(server)) = (limits, server_of(shell, &dir)) {
        crate::restricted::still_there(&server, &limits);
        session.restricted_on(server, limits);
    }
    if is_remote(shell) {
        session.opened_for(dir);
    }
}

/// A shell on a server for `folder` there, within what its code may open.
/// `None` when that is everything.
fn limited_there(
    app: &App,
    ctx: &egui::Context,
    folder: &std::path::Path,
    shell: &Shell,
    size: Size,
    before: Option<&str>,
) -> Result<Option<Session>, String> {
    let Some(server) = server_of(shell, folder) else {
        return Ok(None);
    };
    let Some(limits) = crate::restricted::limits_typed_there(app, &server, folder)? else {
        return Ok(None);
    };
    session_there(app, ctx, folder, shell, server, limits, size, before).map(Some)
}

/// A shell in `folder`, which is on `server`, within `limits` there.
#[allow(clippy::too_many_arguments)]
fn session_there(
    app: &App,
    ctx: &egui::Context,
    folder: &std::path::Path,
    shell: &Shell,
    server: Server,
    limits: nex_fence::Limits,
    size: Size,
    before: Option<&str>,
) -> Result<Session, String> {
    let keep = super::keep::of(app, shell);
    let keep = keep.as_ref();
    let mut session = if server.distro().is_some() {
        let dir = Some(folder.to_path_buf());
        Session::shell(
            ctx,
            dir,
            size,
            shell,
            &[],
            false,
            Some(&limits),
            before,
            keep,
        )?
    } else {
        let dir = nex_core::there::path_on(&server, folder).unwrap_or_default();
        let script = limits.there(&super::session::limited_shell(&dir));
        let script = nex_core::ssh::login_shell(&server, &nex_core::there::sh(&script));
        let limited = Shell {
            kind: Kind::Program(remote_argv(&server, &script)),
            ..shell.clone()
        };
        Session::shell(ctx, None, size, &limited, &[], false, None, before, keep)?
    };
    session.restricted_on(server, limits);
    Ok(session)
}

/// The variables of the toolchains of the projects `dir` is in.
fn toolchain(app: &mut App, dir: &std::path::Path) -> Vec<(String, String)> {
    // (an environment that came with the project has its own `ls`)
    match crate::toolchains::python_of(app, dir) {
        Some(py) if crate::trust::held_with(app, dir, &py.prefix) => {
            crate::trust::held(dir, "its Python environment in the terminal");
            Vec::new()
        }
        _ => crate::toolchains::activated(app, dir),
    }
}

/// A shell in a terminal of its own, with the toolchains of the projects
/// `dir` is in.
pub(super) fn new_pane(
    app: &mut App,
    ctx: &egui::Context,
    dir: Option<PathBuf>,
    shell: &Shell,
    size: Size,
    before: Option<&str>,
) -> Result<Pane, String> {
    let remote = dir.clone().filter(|_| is_remote(shell));
    let limited = match &dir {
        Some(d) => limited_there(app, ctx, d, shell, size, before)?,
        None => None,
    };
    if let Some(mut session) = limited {
        if let Some(d) = remote {
            session.opened_for(d);
        }
        return Ok(Pane::new(session, Some(shell.clone())));
    }
    // a remote folder's stand-in is no place to work in
    let dir = dir.filter(|d| nex_core::ssh::locate(d).is_none());
    let env = match &dir {
        Some(d) if !is_remote(shell) => toolchain(app, d),
        _ => Vec::new(),
    };
    let limits = match (&dir, &shell.kind) {
        (Some(d), Kind::Program(_)) if !is_remote(shell) => {
            crate::restricted::limits_typed(app, d, &env)?
        }
        _ => None,
    };
    // (without the scripts, bash asks for files that are closed to it)
    let marked = crate::settings_json::terminal().shell_integration || limits.is_some();
    let limits = limits.as_ref();
    let keep = super::keep::of(app, shell);
    let mut session = Session::shell(
        ctx,
        dir,
        size,
        shell,
        &env,
        marked,
        limits,
        before,
        keep.as_ref(),
    )?;
    if let Some(d) = remote {
        session.opened_for(d);
    }
    Ok(Pane::new(session, Some(shell.clone())))
}

/// The shell typed in once more, in its folder, beside it or under it.
fn split(app: &mut App, ctx: &egui::Context, beside: bool) {
    app.terminal.open = true;
    app.terminal.focus = true;
    let Some((shell, dir)) = app
        .terminal
        .active_shell()
        .map(|(_, p)| (p.shell.clone(), p.session.cwd()))
    else {
        new_terminal(app, ctx, None);
        return;
    };
    let place = Place::Split { beside };
    match shell {
        Some(shell) => launch(app, ctx, dir, &shell, place, None),
        None => start(app, ctx, dir, place),
    }
}

/// Closes a shell; with the last one the panel goes too.
fn close(app: &mut App, id: u64) {
    app.terminal.close(id);
    if app.terminal.tabs.is_empty() && app.terminal.picker.is_none() {
        app.terminal.open = false;
        app.tab().view.focus = true;
    } else {
        app.terminal.focus = true;
    }
}

/// Closes the shells that ended, and the panel with the last terminal. One
/// that failed before anything was typed stays: what it wrote says why.
fn close_ended(app: &mut App, ctx: &egui::Context) {
    let mut ended = Vec::new();
    for (id, p) in &mut app.terminal.panes {
        if !p.session.exited() {
            continue;
        }
        match p.session.exit_code() {
            Some(0) => ended.push(*id),
            _ if p.used => ended.push(*id),
            Some(_) => {}
            // its output is over, its exit code is not known yet
            None => ctx.request_repaint_after(Duration::from_millis(50)),
        }
    }
    if ended.is_empty() {
        return;
    }
    let focused = has_focus(ctx);
    for id in ended {
        app.terminal.close(id);
    }
    let t = &mut app.terminal;
    if !t.tabs.is_empty() || t.picker.is_some() {
        t.focus |= focused;
    } else if !t.tasks.is_empty() {
        // the output of a task is a terminal too
        t.showing = t.showing.or(Some(t.tasks.len() - 1));
        t.focus |= focused;
    } else if t.open {
        t.open = false;
        if focused {
            app.tab().view.focus = true;
        }
    }
}

/// The window closes: what the terminals show is kept for the next launch,
/// and so are their programs, for a while.
pub fn on_exit(app: &mut App) {
    super::saved::save_now(app);
    super::keep::on_exit(app);
}

/// The list of shells in the terminal's place: the arrow keys move,
/// Enter (or a digit, or a click) starts one, Escape goes back.
fn picker_ui(app: &mut App, ui: &mut Ui, body: Rect) {
    let t = app.theme;
    let ctx = ui.ctx().clone();
    let id = super::focus_id();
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
    let title = painter.text(
        pos2(body.left() + pad, body.top() + pad),
        Align2::LEFT_TOP,
        crate::native_lang::ui(match p.asks {
            Asks::Shell => "Choose a shell",
            _ => "Which shell should new terminals start?",
        }),
        FontId::proportional(13.0),
        t.text,
    );
    let keys = painter.layout_no_wrap(
        crate::native_lang::ui("↑↓ move   Enter open   1-9 pick   Esc cancel").into_owned(),
        FontId::proportional(12.0),
        t.dim_text,
    );
    let at = pos2(body.right() - pad - keys.size().x, body.top() + pad);
    // (a narrow panel has no room for both)
    if at.x > title.right() + pad {
        painter.galley(at, keys, t.dim_text);
    }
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
                f.layout_no_wrap(
                    crate::native_lang::ui(&s.name).into_owned(),
                    FontId::proportional(13.0),
                    t.text,
                )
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
            crate::native_lang::ui(&s.name),
            FontId::proportional(13.0),
            t.text,
        );
        let mut detail = match s.name == ALWAYS_ASK {
            true => crate::native_lang::ui("The list opens for each new terminal").into_owned(),
            false => s.detail(),
        };
        if s.default {
            detail = crate::said!("default · {detail}");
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
        let asks = p.asks;
        app.terminal.picker = None;
        if asks != Asks::Shell {
            let ask = i + 1 == n;
            let choice = match ask {
                true => DefaultShell::Ask,
                false => DefaultShell::Named(shell.name.clone()),
            };
            set_default(app, &ctx, choice);
            ctx.request_repaint();
            if asks == Asks::Default && !app.terminal.tabs.is_empty() {
                app.terminal.focus = true;
                return;
            }
            if ask {
                open_picker(app, dir, Asks::Shell);
                return;
            }
        }
        launch(app, &ctx, dir, &shell, Place::Tab, None);
        if app.terminal.tabs.is_empty() && matches!(shell.kind, crate::shells::Kind::External(_)) {
            // it opened in Windows Terminal: nothing to show here
            app.terminal.open = false;
            app.tab().view.focus = true;
        } else {
            app.terminal.focus = true;
        }
        ctx.request_repaint();
    } else if cancel {
        app.terminal.picker = None;
        if app.terminal.tabs.is_empty() {
            app.terminal.open = false;
            app.tab().view.focus = true;
        } else {
            app.terminal.focus = true;
        }
        ctx.request_repaint();
    }
}

// ----- the panel ---------------------------------------------------------------

/// Shows the panel, or hides it, as the workspace had it
/// (crate::workspace_panels); its shells go on. `start`: NotepadEX has just
/// started, and `terminal.restore` says whether the panel comes back.
pub fn show(app: &mut App, open: bool, start: bool) {
    if start && !crate::settings_json::terminal().restore {
        return;
    }
    app.terminal.came_back = open && !app.terminal.open;
    app.terminal.open = open;
}

/// The terminal under the editor, while it is open.
pub fn ui(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    close_ended(app, &ctx);
    if !app.terminal.open {
        return;
    }
    super::saved::bring_back(app, &ctx);
    let t = app.theme;
    if app
        .terminal
        .showing
        .is_some_and(|i| i >= app.terminal.tasks.len())
    {
        app.terminal.showing = None;
    }
    if app.terminal.tabs.is_empty()
        && app.terminal.showing.is_none()
        && app.terminal.picker.is_none()
    {
        // one that came back leaves the keyboard to the text, and opens no
        // other program's window
        let back = app.terminal.came_back;
        let outside = |s: Shell| matches!(s.kind, Kind::External(_));
        if back && default_shell().is_some_and(outside) {
            app.terminal.open = false;
        } else {
            new_terminal(app, &ctx, None);
        }
        if back {
            app.terminal.focus = false;
        }
        if !app.terminal.open {
            app.terminal.came_back = false;
            return;
        }
    }
    app.terminal.came_back = false;
    if let Some(p) = &app.terminal.picker {
        // the dev container came up: its shell
        if p.waits() && !container_starting(p.dir.as_deref()) {
            let dir = p.dir.clone();
            app.terminal.picker = None;
            new_terminal(app, &ctx, dir);
        }
    }
    let mut hide = false;
    let mut command = None;
    let shell_shown = app.terminal.showing.is_none() && app.terminal.picker.is_none();
    let restricted =
        shell_shown && (app.terminal.active()).is_some_and(|p| p.session.is_restricted());
    let for_others =
        shell_shown && (app.terminal.active()).is_some_and(|p| p.session.is_for_others());
    let title = match app.terminal.showing.and_then(|i| app.terminal.tasks.get(i)) {
        Some(k) if k.pane.session.is_restricted() => crate::said!("Task: {} (restricted)", k.label),
        Some(k) => crate::said!("Task: {}", k.label),
        None if app.terminal.picker.is_some() => {
            crate::native_lang::ui("Choose a shell").into_owned()
        }
        None => app
            .terminal
            .active()
            .map(|p| p.session.title())
            .unwrap_or_default(),
    };
    let place = app.panels.dock.place(DOCK_KEY, crate::dock::Place::Bottom);
    let mut dock = std::mem::take(&mut app.panels.dock);
    dock.show(ui, DOCK_KEY, place, 220.0, t.bg, |ui, dock| {
        // caption: title, the buttons, and the dock's own
        let caption = dock.caption(ui, DOCK_KEY, &crate::said!("Terminal - {title}"), place, &t);
        hide = caption.close;
        let bar = caption.bar;
        let mut x = bar.right() - 2.0;
        let mut button = |ui: &mut Ui, key: &str, label: &str, tip: &str| {
            let tip = crate::shortcuts::shown(tip);
            let font = FontId::proportional(12.0);
            let g = ui.painter().layout_no_wrap(crate::native_lang::ui(label).into_owned(), font, t.text);
            let r = Rect::from_min_max(
                pos2(x - g.size().x - 10.0, bar.top() + 2.0),
                pos2(x, bar.bottom() - 2.0),
            );
            // no room left in a narrow panel
            if r.left() < bar.left() + 60.0 {
                return false;
            }
            x = r.left() - 2.0;
            let resp = ui.interact(r, ui.scope_id().with(("terminal_btn", key)), Sense::click());
            crate::a11y::button(&resp, &tip);
            ui.painter()
                .rect_filled(r, 2.0, if resp.hovered() { t.hot_bg } else { t.soft_bg });
            ui.painter().galley(
                pos2(r.left() + 5.0, r.center().y - g.size().y / 2.0),
                g,
                t.text,
            );
            resp.on_hover_text(tip).clicked()
        };
        if let Some((_, label)) = &app.terminal.shared {
            if button(
                ui,
                "Shared",
                label,
                "The others in the session see a terminal of yours. Click to stop sharing it",
            ) {
                command = Some(crate::collab::CMD_STOP_TERMINAL);
            }
        }
        if for_others {
            let tip = "Made for the others: of your files it opens the folder that was shared, and it connects to the sites you allowed. A new terminal is as you know it. Click for the choices";
            if button(ui, "Restricted", "Limited", tip) {
                command = Some(crate::collab::CMD_WINDOW);
            }
        } else if restricted {
            let tip = format!(
                "{} Once you trust the folder, a new terminal runs without limits. Click for Restricted Mode",
                crate::restricted::ABOUT
            );
            if button(ui, "Restricted", "Restricted", &tip) {
                command = Some(crate::restricted::CMD_RESTRICTED);
            }
        }
        if button(
            ui,
            "Shells",
            "▾",
            "Start another terminal: choose its shell from the list",
        ) {
            command = Some(CMD_TERMINAL_CHOOSE);
        }
        if button(
            ui,
            "New",
            "New",
            "Start another terminal with the default shell",
        ) {
            command = Some(CMD_TERMINAL_NEW);
        }
        if button(
            ui,
            "Split",
            "Split",
            "Another shell beside this one (Ctrl+Shift+D; Ctrl+Shift+E: under it)",
        ) {
            command = Some(CMD_TERMINAL_SPLIT_RIGHT);
        }
        if button(ui, "Find", "Find", "Search the terminal (Ctrl+Shift+F)") {
            command = Some(CMD_TERMINAL_FIND);
        }
        if button(
            ui,
            "Copy",
            "Copy",
            "Copy the selected text, or all the text on screen",
        ) {
            if let Some(p) = app.terminal.active() {
                let text = p.selected_text().unwrap_or_else(|| {
                    let s = p.session.screen();
                    s.vt().contents()
                });
                ui.ctx().copy_text(text);
            }
        }
        // the task terminals, and the shells: a click shows one
        let term = &mut app.terminal;
        let mut pick = None;
        let mut drop = None;
        for (i, k) in term.tasks.iter().enumerate().rev() {
            let mark = match k.exit {
                None => "▶",
                Some(0) => "✓",
                Some(_) => "✗",
            };
            let shown = term.showing == Some(i);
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
            let tip = match (k.pane.session.is_restricted(), k.exit) {
                (false, _) => tip,
                (true, None | Some(0)) => format!("{tip}\n{}", crate::restricted::ABOUT),
                (true, Some(_)) => format!("{tip}\n{}", crate::restricted::HINT),
            };
            if button(ui, &format!("task {i}"), &label, &tip) {
                if shown && k.exit.is_some() {
                    drop = Some(i);
                } else {
                    pick = Some((Some(i), 0));
                }
            }
        }
        if term.tabs.len() > 1 || !term.tasks.is_empty() && !term.tabs.is_empty() {
            for (i, tab) in term.tabs.iter().enumerate().rev() {
                let name = term
                    .panes
                    .get(&tab.active)
                    .and_then(|p| p.shell.as_ref())
                    .map_or("Shell", |s| s.name.as_str());
                let mut label = format!("{} {name}", i + 1);
                let n = tab.tree.panes().len();
                if n > 1 {
                    label.push_str(&format!(" ({n})"));
                }
                let shared = term.shared.as_ref().map(|s| s.0);
                if shared.is_some_and(|id| tab.tree.panes().contains(&id)) {
                    label.push_str(" - shared");
                }
                if term.showing.is_none() && term.picker.is_none() && term.tab == i {
                    label = format!("[{label}]");
                }
                let title = term
                    .panes
                    .get(&tab.active)
                    .map(|p| p.session.title())
                    .unwrap_or_default();
                let tip = format!("{title}\nClick to show");
                if button(ui, &format!("shell {i}"), &label, &tip) {
                    pick = Some((None, i));
                }
            }
        }
        if let Some(i) = drop {
            term.tasks.remove(i);
            term.showing = None;
        } else if let Some((task, tab)) = pick {
            term.showing = task;
            if task.is_none() {
                term.tab = tab;
            }
            term.picker = None;
            term.focus = true;
        }
        let body = ui.available_rect_before_wrap();
        // the panel keeps its size
        ui.allocate_rect(body, Sense::hover());
        if app.terminal.picker.is_some() && app.terminal.showing.is_none() {
            picker_ui(app, ui, body);
        } else {
            panes_ui(app, ui, body);
        }
    });
    app.panels.dock = dock;
    if hide {
        app.terminal.open = false;
        app.tab().view.focus = true;
    }
    if let Some(id) = command {
        if crate::collab::handles(id) {
            crate::collab::run(app, &ctx, id);
        } else if id == crate::restricted::CMD_RESTRICTED {
            crate::restricted::run(app, &ctx);
        } else {
            run(app, &ctx, id);
        }
    }
}

/// The task's terminal, or the panes of the tab shown.
fn panes_ui(app: &mut App, ui: &mut Ui, body: Rect) {
    let t = app.theme;
    let ctx = ui.ctx().clone();
    // where the files named in the output may be
    let mut folders = app.panels.folders.clone();
    folders.extend(crate::git::current_root(app));
    let zoom = app.terminal_zoom;
    let term = &mut app.terminal;
    if std::mem::take(&mut term.focus) {
        ui.memory_mut(|m| m.request_focus(focus_id()));
    }
    let mut acts: Vec<(u64, Act)> = Vec::new();
    let mut places = Vec::new();
    if let Some(k) = term.showing.and_then(|i| term.tasks.get_mut(i)) {
        let (size, a) = k.pane.ui(ui, body, true, focus_id(), &t, &folders, zoom);
        term.size = size;
        acts.extend(a.into_iter().map(|a| (0, a)));
    } else if let Some(tab) = term.tabs.get_mut(term.tab) {
        let (at, bars) = tab.tree.place(body);
        places = at;
        for bar in &bars {
            let id = ui.scope_id().with(("terminal_bar", &bar.path));
            let resp = ui
                .interact(bar.rect, id, Sense::drag())
                .on_hover_cursor(if bar.beside {
                    egui::CursorIcon::ResizeHorizontal
                } else {
                    egui::CursorIcon::ResizeVertical
                });
            crate::a11y::hidden(&resp);
            let hot = resp.hovered() || resp.dragged();
            ui.painter()
                .rect_filled(bar.rect, 0.0, if hot { t.hot_edge } else { t.bg });
            if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                let ratio = if bar.beside {
                    (p.x - bar.area.left() - BAR / 2.0) / (bar.area.width() - BAR).max(1.0)
                } else {
                    (p.y - bar.area.top() - BAR / 2.0) / (bar.area.height() - BAR).max(1.0)
                };
                tab.tree.set_ratio(&bar.path, ratio);
            }
        }
        for (id, rect) in &places {
            let Some(pane) = term.panes.get_mut(id) else {
                continue;
            };
            let active = tab.active == *id;
            pane.beside = places.len() > 1;
            let wid = if active {
                focus_id()
            } else {
                focus_id().with(*id)
            };
            let (size, a) = pane.ui(ui, *rect, active, wid, &t, &folders, zoom);
            if active {
                term.size = size;
                if places.len() > 1 {
                    ui.painter().hline(
                        rect.x_range(),
                        rect.top() + 0.5,
                        Stroke::new(1.0, t.accent),
                    );
                }
            }
            acts.extend(a.into_iter().map(|a| (*id, a)));
        }
    }
    for (id, act) in acts {
        match act {
            Act::Activate => {
                let term = &mut app.terminal;
                if let Some(tab) = term.tabs.get_mut(term.tab).filter(|_| id != 0) {
                    tab.active = id;
                }
                term.focus = true;
            }
            Act::Go(key) => {
                if let Some(to) = neighbour(&places, id, key) {
                    let term = &mut app.terminal;
                    if let Some(tab) = term.tabs.get_mut(term.tab) {
                        tab.active = to;
                    }
                    term.focus = true;
                }
            }
            Act::Run(command) => run(app, &ctx, command),
            Act::Zoom(steps) => app.zoom_terminals(steps),
            Act::Again => {
                let Some((_, p)) = app.terminal.active_shell().filter(|p| p.0 == id) else {
                    continue;
                };
                let (shell, dir) = (p.shell.clone(), p.session.cwd());
                if let Some(shell) = shell {
                    launch(app, &ctx, dir, &shell, Place::Instead(id), None);
                    app.terminal.focus = true;
                }
            }
            Act::OpenUrl(url) => crate::netpath::open_link(&ctx, &url),
            Act::OpenPath { path, line, column } => open_path(app, &ctx, &path, line, column),
        }
        ctx.request_repaint();
    }
}

/// Opens a file named in the output at its line and column (from 1); a
/// folder in the file manager.
fn open_path(
    app: &mut App,
    ctx: &egui::Context,
    path: &std::path::Path,
    line: Option<usize>,
    column: Option<usize>,
) {
    if crate::drives::is_dir(path) == Some(true) {
        if let Err(e) = crate::platform::reveal_in_file_manager(path) {
            app.notify(ctx, format!("{}: {e}", path.display()));
        }
        return;
    }
    app.open_path_then(path, move |app| place_caret(app.tab(), line, column));
}

/// Goes to `line` and `column` (from 1).
fn place_caret(tab: &mut crate::app::Tab, line: Option<usize>, column: Option<usize>) {
    tab.view.focus = true;
    if let Some(line) = line {
        let line = line
            .saturating_sub(1)
            .min(tab.doc.len_lines().saturating_sub(1));
        let len = tab.doc.line_text(line).chars().count();
        let col = column.unwrap_or(1).saturating_sub(1).min(len);
        let pos = tab.doc.line_start(line) + col;
        tab.doc.set_caret(pos, false);
        tab.view.reveal_caret = true;
        tab.view.desired_col = None;
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn pane() -> Pane {
        let ctx = egui::Context::default();
        let argv = ["/bin/cat".to_string()];
        Pane::new(
            Session::program(&ctx, None, Size::default(), &argv, &[], None).unwrap(),
            None,
        )
    }

    #[test]
    fn shells_open_split_and_close() {
        let mut t = Terminal::default();
        t.add(pane(), Place::Tab);
        t.add(pane(), Place::Split { beside: true });
        t.add(pane(), Place::Split { beside: false });
        assert_eq!(t.tabs.len(), 1);
        assert_eq!(t.tabs[0].tree.panes(), [1, 2, 3]);
        assert_eq!(t.tabs[0].active, 3);
        t.add(pane(), Place::Tab);
        assert_eq!((t.tabs.len(), t.tab), (2, 1));
        t.close(4);
        assert_eq!((t.tabs.len(), t.tab), (1, 0));
        t.close(3);
        assert_eq!(t.tabs[0].active, 2);
        t.add(pane(), Place::Instead(2));
        assert_eq!(t.tabs[0].tree.panes(), [1, 2]);
        t.close(1);
        t.close(2);
        assert!(t.tabs.is_empty() && t.panes.is_empty());
        assert!(t.active().is_none());
    }
}
