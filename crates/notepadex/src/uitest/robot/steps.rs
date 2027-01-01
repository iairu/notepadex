//! What the robot does: one step at a time, chosen at random from what is on
//! the screen. A step says all that is needed to do it again.

use super::kill;
use crate::uitest::driver::{Seen, Ui};
use crate::uitest::menus::{buttons, new_buttons};
use crate::uitest::work_dir;
use egui::accesskit::Role;
use egui::{pos2, Event, Key, Modifiers, PointerButton, Pos2};
use nex_damaged::Rng;
use serde::{Deserialize, Serialize};

pub const SIZE: egui::Vec2 = egui::vec2(1200.0, 800.0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Step {
    Type(String),
    Paste(String),
    Key {
        key: String,
        ctrl: bool,
        shift: bool,
        alt: bool,
        times: u32,
    },
    /// Something on the screen. It is looked for near `at` first.
    Click {
        label: String,
        role: String,
        at: (f32, f32),
        right: bool,
    },
    /// Any place in the window.
    ClickAt((f32, f32)),
    Drag((f32, f32), (f32, f32)),
    Wheel((f32, f32), f32),
    Menu(Vec<String>),
    /// File > Open, answered with this file of the working folder.
    Open(String),
    SaveAs(String),
    /// Another program writes this into a file.
    Outside(String, String),
    /// Runs a task of the project ([`tasks`]).
    Task(String),
    /// A task writes this into a file (on Unix).
    TaskWrites(String, String),
    /// Debugs the document in front with [`super::adapter`], which does what
    /// follows from this number.
    Debug(u64),
    /// An entry of Run > Debug.
    Debugger(String),
    /// What a Notepad++ plugin does.
    Plugin(Vec<super::plugin::Message>),
    /// File > Open from Server, with this file.
    OpenRemote(String),
    /// File > Save to Server, over what is there.
    SaveRemote(String),
    /// Saves, and says yes when the file was changed on the server.
    SaveOver,
    /// Another user of the server writes this into a file.
    OutsideRemote(String, String),
    /// A folder of the server in the Explorer.
    RemoteFolder,
    /// Whether the server can be reached.
    Reachable(bool),
    /// Every answer of the server takes so many milliseconds.
    Slow(u64),
    /// A new shell in the terminal.
    Shell,
    /// A line typed into the shell shown.
    ShellSays(String),
    /// A command of the terminal, by its number.
    ShellEntry(i32),
    /// Undoes up to so many edits and does them again.
    UndoRedo(u32),
    Wait(f32),
    /// Nothing is touched until the session has to be stored.
    Rest,
    /// The window's close button.
    Close,
    /// The program is killed at its nth step on the disk from now...
    KillOnDisk(u32),
    /// ...or after so many microseconds...
    KillAfter(u64),
    /// ...or now.
    Kill,
}

/// What would leave the window, take the computer's own programs, or wait
/// for something that never comes.
const LEFT_ALONE: &[&str] = &[
    "Terminal",
    "Collaborat",
    "Update",
    "Install",
    "Voice",
    "Record Audio",
    "Dictat",
    "Microphone",
    "Dev Container",
    "Sync",
    "Restart",
];

fn left_alone(label: &str) -> bool {
    LEFT_ALONE.iter().any(|l| label.contains(l))
}

fn pick<'a, T>(rng: &mut Rng, of: &'a [T]) -> &'a T {
    &of[rng.below(of.len())]
}

fn one_in(rng: &mut Rng, n: usize) -> bool {
    rng.below(n) == 0
}

/// Words nobody else writes, so that a lost one is seen.
fn words(rng: &mut Rng, most: usize) -> String {
    const OTHERS: &[&str] = &[
        "é",
        "ß",
        "→",
        "日本語",
        "😀",
        "👩‍👧",
        "e\u{301}",
        "שלום",
        "\u{a0}",
        "0",
        "-1",
        "the",
        "if",
    ];
    let n = 1 + rng.below(most);
    let word = |rng: &mut Rng| match one_in(rng, 6) {
        true => pick(rng, OTHERS).to_string(),
        false => format!("w{:04x}", rng.below(0x10000)),
    };
    (0..n).map(|_| word(rng) + " ").collect()
}

/// A text of several lines.
pub fn lines(rng: &mut Rng, most: usize) -> String {
    let n = 1 + rng.below(most);
    (0..n).map(|_| words(rng, 8) + "\n").collect()
}

fn file_name(rng: &mut Rng) -> String {
    let ext = pick(
        rng,
        &[
            "txt", "txt", "md", "rs", "json", "csv", "log", "html", "xml",
        ],
    );
    format!("r{:05}.{ext}", rng.below(100_000))
}

const KEYS: &[(&str, bool, bool, bool)] = &[
    // key, Ctrl, Shift, Alt
    ("Enter", false, false, false),
    ("Enter", false, false, false),
    ("Tab", false, false, false),
    ("Tab", false, true, false),
    ("Backspace", false, false, false),
    ("Backspace", true, false, false),
    ("Delete", false, false, false),
    ("Escape", false, false, false),
    ("Left", false, false, false),
    ("Right", false, false, false),
    ("Up", false, false, false),
    ("Down", false, false, false),
    ("Up", false, true, false),
    ("Down", false, true, false),
    ("Right", true, true, false),
    ("Down", false, true, true),
    ("Up", true, true, false),
    ("Home", false, false, false),
    ("End", false, false, false),
    ("Home", true, false, false),
    ("End", true, false, false),
    ("PageUp", false, false, false),
    ("PageDown", false, true, false),
    ("A", true, false, false),
    ("C", true, false, false),
    ("X", true, false, false),
    ("V", true, false, false),
    ("Z", true, false, false),
    ("Z", true, false, false),
    ("Y", true, false, false),
    ("D", true, false, false),
    ("L", true, false, false),
    ("Tab", true, false, false),
    ("F", true, false, false),
    ("H", true, false, false),
    ("G", true, false, false),
    ("F2", true, false, false),
    ("F2", false, false, false),
    ("F3", false, false, false),
];

fn key(name: &str, ctrl: bool, shift: bool, alt: bool, times: u32) -> Step {
    Step::Key {
        key: name.into(),
        ctrl,
        shift,
        alt,
        times,
    }
}

fn a_place(rng: &mut Rng) -> (f32, f32) {
    let mut of = |n: f32| rng.below(n as usize) as f32;
    (of(SIZE.x), of(SIZE.y))
}

fn click(s: &Seen, right: bool) -> Step {
    let at = s.rect.center();
    Step::Click {
        label: s.label.clone(),
        role: format!("{:?}", s.role),
        at: (at.x, at.y),
        right,
    }
}

fn can_be_clicked(s: &Seen) -> bool {
    let roles = [
        Role::Button,
        Role::CheckBox,
        Role::RadioButton,
        Role::ComboBox,
        Role::Tab,
        Role::ListItem,
        Role::ListBoxOption,
        Role::TextInput,
        Role::Slider,
        Role::SpinButton,
        Role::Link,
        Role::TreeItem,
        Role::MenuItem,
    ];
    let window = egui::Rect::from_min_size(Pos2::ZERO, SIZE);
    s.enabled
        && roles.contains(&s.role)
        && window.contains(s.rect.center())
        && !left_alone(&s.label)
}

/// The box in front that has to be answered first, if there is one.
pub fn question(ui: &Ui) -> Option<egui::Rect> {
    (ui.h.ctx).memory(|m| m.area_rect(m.top_modal_layer()?.id))
}

/// The files of a folder that can be opened, by name.
fn files_of(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// The next step. May open menus to see what is in them. `others` of 100
/// steps have to do with other programs.
pub fn choose(ui: &mut Ui, rng: &mut Rng, others: usize) -> Step {
    let seen: Vec<Seen> = ui.seen().into_iter().filter(can_be_clicked).collect();
    let question = question(ui);
    let is_asked = |s: &&Seen| match question {
        Some(r) => r.contains(s.rect.center()),
        None => s.dialog.is_some(),
    };
    let in_dialogs: Vec<&Seen> = seen.iter().filter(is_asked).collect();
    if !in_dialogs.is_empty() && !one_in(rng, 4) {
        return match one_in(rng, 5) {
            true => key("Escape", false, false, false, 1),
            false => click(in_dialogs[rng.below(in_dialogs.len())], false),
        };
    }
    if rng.below(100) < others {
        return other_programs(ui, rng);
    }
    match rng.below(100) {
        0..=27 => Step::Type(words(rng, 4)),
        28..=47 => {
            let (name, ctrl, shift, alt) = *pick(rng, KEYS);
            let times = if one_in(rng, 3) { 1 + rng.below(8) } else { 1 };
            key(name, ctrl, shift, alt, times as u32)
        }
        48..=51 => {
            let most = if one_in(rng, 5) { 400 } else { 6 };
            Step::Paste(lines(rng, most))
        }
        52..=55 => key("S", true, one_in(rng, 5), false, 1),
        56..=58 => key("N", true, false, false, 1),
        59..=61 => key("W", true, false, false, 1),
        62..=63 => key("T", true, true, false, 1),
        64..=65 => Step::SaveAs(file_name(rng)),
        66..=68 => {
            let names = files_of(&work_dir());
            let name = match names.is_empty() {
                true => return Step::Wait(1.0),
                false => pick(rng, &names).clone(),
            };
            match one_in(rng, 4) {
                true => Step::Outside(name, lines(rng, 4)),
                false => Step::Open(name),
            }
        }
        69..=79 => a_menu_entry(ui, rng).unwrap_or(Step::Wait(0.5)),
        80..=87 if !seen.is_empty() => click(pick(rng, &seen), one_in(rng, 8)),
        88..=89 => Step::ClickAt(a_place(rng)),
        90 => Step::Drag(a_place(rng), a_place(rng)),
        91 => Step::Wheel(a_place(rng), rng.below(600) as f32 - 300.0),
        92..=93 => Step::UndoRedo(1 + rng.below(30) as u32),
        94..=96 => Step::Rest,
        97 => Step::Close,
        _ => Step::Wait(rng.below(30) as f32 / 10.0),
    }
}

// ----- tasks, the debugger, plugins and servers -----------------------------------

/// The tasks of the project. What they say is the same in every shell.
pub const TASKS: &str = r#"[
    {"label": "Say", "command": "echo 'a.txt:1:1: error: odd'; echo 'b.md:2:1: warning: odder'"},
    {"label": "Fail", "command": "echo 'gone.c:3:1: error: no'; exit 3"},
    {"label": "Many", "command": "cat", "args": ["long.txt", "long.txt"]},
    {"label": "Sleep", "command": "sleep 600", "allow_concurrent_runs": true},
    {"label": "After", "command": "echo after", "depends_on": ["Say", "Many"], "hide": "always"},
    {"label": "Never", "command": "echo never", "depends_on": ["Fail"], "reveal": "never"}
]"#;
const TASK_LABELS: &[&str] = &["Say", "Fail", "Many", "Sleep", "After", "Never"];

/// What a task writes comes from here: a file for each, as one that is late
/// must not find what the next one is to write.
fn staged(name: &str, text: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (name, text).hash(&mut h);
    format!(".task-writes-{:x}", h.finish())
}

/// There is a server to open files from.
fn has_server() -> bool {
    std::env::var_os("NOTEPADEX_SSH").is_some()
}

fn is_debugging(ui: &mut Ui) -> bool {
    crate::debugger::is_live(ui.app())
}

/// A step that needs another program, or plays one.
fn other_programs(ui: &mut Ui, rng: &mut Rng) -> Step {
    if is_debugging(ui) && !one_in(rng, 3) {
        let (_, entry) = *pick(rng, crate::debugger::COMMANDS);
        return Step::Debugger(entry.into());
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if one_in(rng, 4) {
        return super::shells::choose(ui, rng);
    }
    match rng.below(20) {
        0..=2 => Step::Task(pick(rng, TASK_LABELS).to_string()),
        3 if cfg!(unix) => {
            let names = files_of(&work_dir());
            match names.is_empty() {
                true => Step::TaskWrites(file_name(rng), lines(rng, 4)),
                false => Step::TaskWrites(pick(rng, &names).clone(), lines(rng, 4)),
            }
        }
        4..=5 => Step::Debug(rng.below(1 << 30) as u64),
        6..=9 => Step::Plugin(super::plugin::choose(ui, rng)),
        _ if has_server() => on_server(rng),
        _ => Step::Plugin(super::plugin::choose(ui, rng)),
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn on_server(rng: &mut Rng) -> Step {
    use super::server;
    let dir = kill::dir().unwrap_or_default();
    if !server::is_reachable(&dir) && one_in(rng, 3) {
        return Step::Reachable(true);
    }
    let names = files_of(&server::home(&dir));
    let name = match names.is_empty() {
        true => file_name(rng),
        false => pick(rng, &names).clone(),
    };
    match rng.below(20) {
        0..=6 => Step::OpenRemote(name),
        7..=9 => Step::SaveRemote(match one_in(rng, 4) {
            true => name,
            false => file_name(rng),
        }),
        10 => Step::SaveOver,
        11..=13 => Step::OutsideRemote(name, lines(rng, 4)),
        14 => Step::RemoteFolder,
        15..=16 => Step::Reachable(one_in(rng, 3)),
        _ => Step::Slow(rng.below(40) as u64),
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn on_server(rng: &mut Rng) -> Step {
    Step::Wait(rng.below(30) as f32 / 10.0)
}

fn run_task(ui: &mut Ui, label: &str) {
    let ctx = ui.h.ctx.clone();
    crate::tasks::run(ui.app(), &ctx, crate::tasks::CMD_TASK_SPAWN);
    ui.frame();
    ui.type_text(label);
    ui.key(Modifiers::NONE, Key::Enter);
}

/// The document in front, or no file at all, in a debugger whose adapter
/// makes everything up.
fn debug(ui: &mut Ui, seed: u64) {
    use nex_ext_host::dap::{AdapterStart, SessionStart};
    let port = std::env::var(super::ADAPTER).ok();
    let Some(port) = port.and_then(|p| p.parse::<u16>().ok()) else {
        return;
    };
    let ctx = ui.h.ctx.clone();
    let file = ui.app().doc().path.clone().unwrap_or_default();
    let start = SessionStart {
        adapter_id: "Robot".into(),
        adapter: AdapterStart {
            tcp: Some(("127.0.0.1".into(), port, None)),
            ..Default::default()
        },
        request: "launch".into(),
        configuration: serde_json::json!({"seed": seed, "program": file}),
        ..Default::default()
    };
    crate::debugger::start_session(ui.app(), &ctx, "Robot".into(), start);
    ui.settle();
}

/// Draws until nothing is on its way to or from a server, or for so long.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn until_sent(ui: &mut Ui, seconds: u64) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    while ui.app().sftp.conns.busy > 0 || ui.app().saves.any() {
        if std::time::Instant::now() > end {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        ui.frame();
    }
    true
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn server_step(ui: &mut Ui, step: &Step) {
    use super::server;
    let dir = kill::dir().unwrap_or_default();
    let url = |name: &str| {
        let path = server::home(&dir).join(name);
        format!("sftp://{}{}", server::NAME, path.display())
    };
    // yes to all that is asked from here on, until it is on the server
    let agreed = |ui: &mut Ui, f: &mut dyn FnMut(&mut Ui)| {
        server::may_overwrite(&dir, true);
        for _ in 0..3 {
            rfd::script::answer_message(rfd::MessageDialogResult::Yes);
        }
        f(ui);
        until_sent(ui, 10);
        rfd::script::forget_answers();
        server::may_overwrite(&dir, false);
    };
    match step {
        Step::OpenRemote(name) => {
            ui.app().open_path(std::path::Path::new(&url(name)));
            ui.settle();
        }
        Step::SaveRemote(name) => {
            let ctx = ui.h.ctx.clone();
            crate::sftp::dev_open(ui.app(), &url(""));
            crate::sftp::run(ui.app(), &ctx, crate::sftp::CMD_SAVE);
            until_sent(ui, 5);
            ui.settle();
            let of_window = |s: &Seen| s.dialog.as_deref() == Some("Save to Server (SFTP)");
            let seen: Vec<Seen> = ui.seen().into_iter().filter(of_window).collect();
            let field = seen
                .iter()
                .rfind(|s| s.role == Role::TextInput && s.enabled);
            if let Some(field) = field {
                ui.click_at(field.rect.center());
                ui.key(CTRL, Key::A);
                ui.type_text(name);
                let button = ui.seen().into_iter().find(|s| s.label == "Save Here");
                if let Some(button) = button.filter(|b| b.enabled) {
                    agreed(ui, &mut |ui| ui.click_at(button.rect.center()));
                }
            }
        }
        Step::SaveOver => agreed(ui, &mut |ui| ui.key(CTRL, Key::S)),
        Step::OutsideRemote(name, text) => server::others(&dir, name, text),
        Step::RemoteFolder => {
            let on = nex_core::ssh::Server::parse(server::NAME).unwrap();
            let folder = server::home(&dir).display().to_string();
            crate::remote::open_folder(ui.app(), &on, &folder);
            ui.settle();
        }
        Step::Reachable(yes) => server::reachable(&dir, *yes),
        Step::Slow(millis) => server::slow(&dir, *millis),
        _ => {}
    }
}

// ----- menus -------------------------------------------------------------------

const MENUS: &[&str] = &[
    "File", "File", "Edit", "Edit", "Edit", "Search", "Search", "View", "View", "Encoding",
    "Language", "Settings", "Tools", "Macro", "Run", "Plugins", "Window", "?",
];

fn menu_title(ui: &Ui, title: &str) -> Option<Seen> {
    let all = buttons(ui);
    all.into_iter()
        .find(|b| b.label == title && b.enabled && b.dialog.is_none())
}

/// Points at an entry, as a hand gets there from the left.
fn point_at(ui: &mut Ui, e: &Seen) {
    ui.hover(pos2(e.rect.left() + 8.0, e.rect.center().y));
    ui.hover(pos2(e.rect.right() - 2.0, e.rect.center().y));
}

fn close_menus(ui: &mut Ui) {
    for _ in 0..2 {
        ui.key(Modifiers::NONE, Key::Escape);
    }
}

fn a_menu_entry(ui: &mut Ui, rng: &mut Rng) -> Option<Step> {
    let title = *pick(rng, MENUS);
    let mut before = buttons(ui);
    let at = menu_title(ui, title)?;
    ui.click_at(at.rect.center());
    let mut entries = new_buttons(ui, &before);
    let mut path = vec![title.to_owned()];
    for _ in 0..4 {
        entries.retain(can_be_clicked);
        if entries.is_empty() {
            break;
        }
        let entry = pick(rng, &entries).clone();
        path.push(entry.label.clone());
        before = buttons(ui);
        point_at(ui, &entry);
        entries = new_buttons(ui, &before);
    }
    close_menus(ui);
    (path.len() > 1).then_some(Step::Menu(path))
}

fn menu(ui: &mut Ui, path: &[String]) {
    let mut before = buttons(ui);
    let Some(title) = menu_title(ui, &path[0]) else {
        return;
    };
    ui.click_at(title.rect.center());
    let mut entries = new_buttons(ui, &before);
    for (n, label) in path[1..].iter().enumerate() {
        let Some(entry) = entries.iter().find(|e| e.label == *label && e.enabled) else {
            return close_menus(ui);
        };
        let entry = entry.clone();
        if n + 2 == path.len() {
            return ui.click_at(entry.rect.center());
        }
        before = buttons(ui);
        point_at(ui, &entry);
        entries = new_buttons(ui, &before);
    }
}

// ----- doing -------------------------------------------------------------------

pub const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

fn pos(at: (f32, f32)) -> Pos2 {
    pos2(at.0, at.1)
}

/// Draws for `seconds` of the program's time.
pub fn wait(ui: &mut Ui, seconds: f32) {
    let until = ui.h.ctx.input(|i| i.time) + seconds as f64;
    while ui.h.ctx.input(|i| i.time) < until {
        ui.frame();
    }
}

fn with_file(ui: &mut Ui, name: &str, modifiers: Modifiers, key: Key) {
    rfd::script::answer_paths([work_dir().join(name)]);
    ui.key(modifiers, key);
    rfd::script::forget_answers();
}

/// Does all of `step` but what the robot itself has to do ([`Step::Rest`],
/// [`Step::Close`]).
pub fn perform(ui: &mut Ui, step: &Step) {
    match step {
        Step::Type(text) => ui.type_text(text),
        Step::Paste(text) => {
            ui.h.event(Event::Paste(text.clone()));
            ui.settle();
        }
        Step::Key {
            key,
            ctrl,
            shift,
            alt,
            times,
        } => {
            let modifiers = Modifiers {
                ctrl: *ctrl,
                command: *ctrl,
                shift: *shift,
                alt: *alt,
                ..Modifiers::NONE
            };
            if let Some(key) = Key::from_name(key) {
                for _ in 0..*times {
                    ui.key(modifiers, key);
                }
            }
        }
        Step::Click {
            label,
            role,
            at,
            right,
        } => {
            let same = |s: &Seen| s.label == *label && format!("{:?}", s.role) == *role;
            let seen = ui.seen().into_iter().filter(same);
            let near = seen
                .map(|s| s.rect.center())
                .min_by(|a, b| (a.distance(pos(*at))).total_cmp(&b.distance(pos(*at))));
            if let Some(at) = near {
                let button = match right {
                    true => PointerButton::Secondary,
                    false => PointerButton::Primary,
                };
                ui.press_at(at, button);
            }
        }
        Step::ClickAt(at) => ui.click_at(pos(*at)),
        Step::Drag(from, to) => {
            let (from, to) = (pos(*from), pos(*to));
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            ui.hover(from);
            ui.h.event(button(from, true));
            for n in 1..=4 {
                ui.frame();
                ui.h.event(Event::PointerMoved(from + (to - from) * (n as f32 / 4.0)));
            }
            ui.frame();
            ui.h.event(button(to, false));
            ui.settle();
        }
        Step::Wheel(at, by) => {
            ui.hover(pos(*at));
            ui.wheel(*by);
        }
        Step::Menu(path) => menu(ui, path),
        Step::Open(name) => with_file(ui, name, CTRL, Key::O),
        Step::SaveAs(name) => with_file(ui, name, CTRL | Modifiers::ALT, Key::S),
        Step::Outside(name, text) => {
            kill::not_counted(|| {
                let _ = std::fs::write(work_dir().join(name), text);
            });
            ui.settle();
        }
        Step::Task(label) => run_task(ui, label),
        Step::TaskWrites(name, text) => {
            let staged = staged(name, text);
            kill::not_counted(|| {
                let _ = std::fs::write(work_dir().join(&staged), text);
            });
            // whole at once: the task may be stopped in the middle
            let file = |name: &str| {
                let path = work_dir().join(name).display().to_string();
                crate::tasks::quote_posix(&path)
            };
            let (from, half, to) = (file(&staged), file(&format!("{staged}-half")), file(name));
            let command = format!("cp {from} {half} && mv -f {half} {to}");
            let ctx = ui.h.ctx.clone();
            crate::tasks::run_one_off(ui.app(), &ctx, &command, false);
            ui.settle();
        }
        Step::Debug(seed) => debug(ui, *seed),
        Step::Debugger(entry) => {
            let known = crate::debugger::COMMANDS.iter().find(|c| c.1 == entry);
            if let Some((id, _)) = known {
                let ctx = ui.h.ctx.clone();
                ui.app().run_command(&ctx, *id);
                ui.settle();
            }
        }
        Step::Plugin(messages) => super::plugin::send(ui, messages),
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        Step::OpenRemote(_)
        | Step::SaveRemote(_)
        | Step::SaveOver
        | Step::OutsideRemote(..)
        | Step::RemoteFolder
        | Step::Reachable(_)
        | Step::Slow(_) => server_step(ui, step),
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        Step::Shell => super::shells::start(ui),
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        Step::ShellSays(line) => super::shells::says(ui, line),
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        Step::ShellEntry(id) => super::shells::entry(ui, *id),
        Step::UndoRedo(times) => {
            // (in the keys of other programs Ctrl+Y is something else)
            let press = |ui: &mut Ui, name: &str, key: Key| {
                let id = crate::resources::command_id(name).unwrap();
                let now = crate::shortcuts::key_of(ui.app(), id);
                if now.is_some_and(|k| k.logical_key == key) {
                    ui.key(CTRL, key);
                } else {
                    let ctx = ui.h.ctx.clone();
                    ui.app().run_command(&ctx, id);
                    ui.settle();
                }
            };
            let mut undone = 0;
            for _ in 0..*times {
                if !ui.app().doc().can_undo() {
                    break;
                }
                press(ui, "IDM_EDIT_UNDO", Key::Z);
                undone += 1;
            }
            for _ in 0..undone {
                press(ui, "IDM_EDIT_REDO", Key::Y);
            }
        }
        Step::Wait(seconds) => wait(ui, *seconds),
        Step::Rest | Step::Close => {}
        Step::KillOnDisk(n) => kill::at_disk_step(*n),
        Step::KillAfter(micros) => kill::after(*micros),
        Step::Kill => kill::now("between two steps"),
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        _ => {}
    }
}
