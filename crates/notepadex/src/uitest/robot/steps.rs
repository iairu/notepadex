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
    /// Undoes up to so many edits and does them again.
    UndoRedo(u32),
    Wait(f32),
    /// Nothing is touched until the session has to be stored.
    Rest,
    /// The window's close button.
    Close,
    /// The program is killed at its nth step on the disk from now...
    KillAtDiskStep(u32),
    /// ...or after so many microseconds...
    KillAfter(u64),
    /// ...or now.
    Kill,
}

/// What would leave the window, take the computer's own programs, or wait
/// for something that never comes.
const LEFT_ALONE: &[&str] = &[
    "Terminal",
    "Run",
    "Task",
    "Debug",
    "Collaborat",
    "Update",
    "Install",
    "Voice",
    "Record Audio",
    "Dictat",
    "Microphone",
    "Dev Container",
    "Server",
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

/// The next step. May open menus to see what is in them.
pub fn choose(ui: &mut Ui, rng: &mut Rng) -> Step {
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
            let mut names: Vec<String> = std::fs::read_dir(work_dir())
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| !n.starts_with('.'))
                .collect();
            names.sort();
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

// ----- menus -------------------------------------------------------------------

const MENUS: &[&str] = &[
    "File", "File", "Edit", "Edit", "Edit", "Search", "Search", "View", "View", "Encoding",
    "Language", "Settings", "Tools", "Macro", "Plugins", "Window", "?",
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
        Step::UndoRedo(times) => {
            let mut undone = 0;
            for _ in 0..*times {
                if !ui.app().doc().can_undo() {
                    break;
                }
                ui.key(CTRL, Key::Z);
                undone += 1;
            }
            for _ in 0..undone {
                ui.key(CTRL, Key::Y);
            }
        }
        Step::Wait(seconds) => wait(ui, *seconds),
        Step::Rest | Step::Close => {}
        Step::KillAtDiskStep(n) => kill::at_disk_step(*n),
        Step::KillAfter(micros) => kill::after(*micros),
        Step::Kill => kill::now("between two steps"),
    }
}
