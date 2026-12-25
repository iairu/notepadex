//! Every entry of every menu, clicked with the pointer.

use super::cases::{After, Case, CASES, NOTHING_TO_SEE};
use super::driver::{Seen, Ui};
use super::{isolated, take_outside, take_ran, work_dir, Problems};
use egui::accesskit::Role;
use egui::{pos2, Key, Modifiers};
use std::path::PathBuf;

/// Ctrl, as egui reports it: "command" on every system but macOS.
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

/// Tall enough for the longest menu.
pub const TALL: egui::Vec2 = egui::vec2(1400.0, 1900.0);

pub const SAMPLE: &str =
    "Third line\nfirst Line\nsecond line\nfirst Line\n\n  indented \n3\n1\n2\n";

/// The files the menus are tried on, in a git repository.
fn files() -> Vec<PathBuf> {
    let dir = work_dir();
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        // an entry may have made it read-only
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, text).unwrap();
        path
    };
    let files = vec![
        write("other.txt", "another file\nwith two lines\n"),
        write("sample.txt", SAMPLE),
    ];
    if dir.join(".git").exists() {
        return files;
    }
    for args in [
        &["init", "-q"][..],
        &["add", "."],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "Sample",
        ],
    ] {
        let _ = std::process::Command::new("git")
            .args(args)
            .current_dir(&dir)
            .status();
    }
    files
}

/// NotepadEX as the menus are tried on it: two files and a new document,
/// the second file edited, with a selection.
fn sample() -> Ui {
    let files = files();
    let mut ui = Ui::sized(false, &files, TALL);
    ui.key(CTRL, Key::N);
    ui.type_text("a new document");
    ui.app().activate(1);
    ui.settle();
    // an edit to undo, and one undone to redo
    let doc = ui.app().doc();
    doc.set_caret(0, false);
    doc.replace_range(0, 0, "x");
    doc.undo();
    let end = doc.len_chars();
    doc.replace_range(end, end, "last");
    doc.select(11, 21);
    ui.clipboard = "PASTED".to_string();
    ui.settle();
    take_ran();
    take_outside();
    ui.window.clear();
    ui
}

pub fn buttons(ui: &Ui) -> Vec<Seen> {
    ui.seen()
        .into_iter()
        .filter(|s| s.role == Role::Button)
        .collect()
}

/// The buttons on the screen that are not in `before`.
pub fn new_buttons(ui: &Ui, before: &[Seen]) -> Vec<Seen> {
    buttons(ui)
        .into_iter()
        .filter(|b| {
            !before
                .iter()
                .any(|a| a.label == b.label && a.rect.min == b.rect.min)
        })
        .collect()
}

/// The titles of the menu bar.
fn bar(ui: &Ui) -> Vec<Seen> {
    let all = buttons(ui);
    let first = all.iter().position(|b| b.label == "File").unwrap();
    let last = all.iter().position(|b| b.label == "?").unwrap();
    all[first..=last].to_vec()
}

#[derive(Clone, Debug)]
struct Entry {
    path: Vec<String>,
    enabled: bool,
}

/// Opens the menu at `path` and returns its entries.
fn open(ui: &mut Ui, path: &[String]) -> Vec<Seen> {
    let title = bar(ui)
        .into_iter()
        .find(|b| b.label == path[0])
        .unwrap_or_else(|| panic!("no menu {}", path[0]));
    let mut before = buttons(ui);
    ui.click_at(title.rect.center());
    let mut entries = new_buttons(ui, &before);
    for name in &path[1..] {
        let entry = entries
            .iter()
            .find(|e| e.label == *name)
            .unwrap_or_else(|| panic!("no {name} in {path:?}"));
        let at = entry.rect;
        before = buttons(ui);
        ui.hover(at.center());
        ui.settle();
        entries = new_buttons(ui, &before);
        // the pointer goes straight across, as a hand does
        ui.hover(pos2(at.right() - 1.0, at.center().y));
    }
    entries
}

/// Every entry of the menu `title` and of its sub-menus.
fn entries(ui: &mut Ui, title: &str) -> Vec<Entry> {
    /// `list` are the entries of the menu `path`, which is open.
    fn walk(ui: &mut Ui, path: &[String], list: Vec<Seen>, out: &mut Vec<Entry>) {
        let mut before = buttons(ui);
        for e in list {
            let mut path = path.to_vec();
            path.push(e.label.clone());
            if e.enabled {
                ui.hover(pos2(e.rect.left() + 8.0, e.rect.center().y));
                ui.hover(pos2(e.rect.right() - 2.0, e.rect.center().y));
                let sub = new_buttons(ui, &before);
                if !sub.is_empty() {
                    walk(ui, &path, sub, out);
                    // back to this menu: the sub-menu stays until another
                    // entry is pointed at
                    before.extend(new_buttons(ui, &before));
                    continue;
                }
            }
            out.push(Entry {
                path,
                enabled: e.enabled,
            });
        }
    }
    let mut out = Vec::new();
    let path = [title.to_string()];
    let list = open(ui, &path);
    walk(ui, &path, list, &mut out);
    close_menus(ui);
    out
}

fn close_menus(ui: &mut Ui) {
    ui.key(Modifiers::NONE, Key::Escape);
    ui.key(Modifiers::NONE, Key::Escape);
    ui.hover(pos2(TALL.x - 300.0, TALL.y - 200.0));
}

/// Some dialogs are kept outside the program's state: they would still be
/// open for the next entry.
pub fn close_dialogs(ui: &mut Ui) {
    for _ in 0..3 {
        let Some(close) = ui.seen().into_iter().find(|s| {
            s.dialog.is_some()
                && s.role == Role::Button
                && ["Close window", "Close", "Cancel", "OK"].contains(&s.label.as_str())
        }) else {
            break;
        };
        ui.click_at(close.rect.center());
    }
}

/// `name` is a menu entry that rightly changes nothing.
fn nothing_to_see(name: &str) -> bool {
    NOTHING_TO_SEE
        .iter()
        .any(|(n, _)| match n.strip_suffix('*') {
            Some(menu) => name.starts_with(menu),
            None => *n == name,
        })
}

/// The entry's name without its tick and its shortcut.
pub fn plain(path: &[String]) -> String {
    let names: Vec<&str> = path
        .iter()
        .map(|p| {
            let p = p.trim_start_matches("✔ ");
            // "Ctrl+Numpad 2"
            if let Some((name, _)) = p.split_once(" Ctrl+Numpad ") {
                return name;
            }
            match p.rsplit_once(' ') {
                Some((name, key)) if is_shortcut(key) => name,
                _ => p,
            }
        })
        .collect();
    names.join(" > ")
}

fn is_shortcut(key: &str) -> bool {
    ["Ctrl+", "Alt+", "Shift+"]
        .iter()
        .any(|m| key.starts_with(m))
        || key
            .strip_prefix('F')
            .is_some_and(|n| n.parse::<u8>().is_ok())
}

/// A document written as in [`cases`]: its text, and the selection.
fn marked(text: &str) -> (String, Option<(usize, usize)>) {
    // positions in the text without the other mark
    let at = |c: char| {
        text.chars()
            .filter(|x| !matches!(x, '«' | '»') || *x == c)
            .position(|x| x == c)
    };
    let caret = at('»');
    let plain = text.replace(['«', '»'], "");
    (plain, caret.map(|c| (at('«').unwrap_or(c), c)))
}

/// Clicks the entry on the case's own document and compares the result.
fn try_case(case: &Case, entry: &Entry, problems: &mut Problems) {
    let name = plain(&entry.path);
    let path = work_dir().join(case.file);
    let (text, selection) = marked(case.text);
    std::fs::write(&path, &text).unwrap();
    let mut ui = Ui::sized(false, &[path], TALL);
    if let Some((anchor, caret)) = selection {
        ui.app().doc().select(anchor, caret);
    }
    ui.settle();
    let ctx = ui.h.ctx.clone();
    for command in case.before {
        let id = crate::resources::command_id(command).unwrap_or_else(|| panic!("no {command}"));
        ui.app().run_command(&ctx, id);
        ui.settle();
    }
    ui.clipboard = "PASTED".to_string();
    let before = State::of(&mut ui);
    let (label, menu) = entry.path.split_last().unwrap();
    let wanted = plain(std::slice::from_ref(label));
    let list = open(&mut ui, menu);
    let item = list
        .iter()
        .find(|i| plain(std::slice::from_ref(&i.label)) == wanted);
    let Some(item) = item.filter(|i| i.enabled) else {
        problems.add(format!(
            "{name} is not there or greyed out for {:?}",
            case.text
        ));
        return;
    };
    ui.click_at(item.rect.center());
    ui.hover(pos2(TALL.x - 300.0, TALL.y - 200.0));
    let changes = before.changes(&State::of(&mut ui));
    let what = format!("{name} on {:?} after {:?}", case.text, case.before);
    match case.after {
        After::Seen => problems.check(!changes.is_empty(), || format!("{what}: nothing happened")),
        After::Clipboard(want) => problems.check(ui.clipboard == want, || {
            format!("{what}: copied {:?}, not {want:?}", ui.clipboard)
        }),
        After::Text(want) => {
            let (text, selection) = marked(want);
            let got = ui.text();
            problems.check(got == text, || format!("{what}: {got:?}, not {text:?}"));
            let sel = ui.app().doc().sel;
            if let Some(want) = selection.filter(|_| got == text) {
                let got = (sel.anchor, sel.caret);
                problems.check(got == want, || {
                    format!("{what}: selection {got:?}, not {want:?}")
                });
            }
        }
    }
    close_dialogs(&mut ui);
}

/// What a command can change, to compare before and after.
struct State {
    texts: Vec<(String, String)>,
    selection: String,
    /// The styled ranges and the bookmarks of each document. What is
    /// painted does not show that some are gone.
    marks: Vec<(Vec<(u8, usize, usize)>, Vec<usize>)>,
    /// The colours of the tabs.
    colours: Vec<Option<u8>>,
    screen: Vec<String>,
    clipboard: String,
    settings: String,
    /// What is painted, where the caret blinks and the mouse has moved.
    painted: Vec<egui::epaint::ClippedShape>,
}

impl State {
    fn of(ui: &mut Ui) -> State {
        let screen = ui
            .seen()
            .into_iter()
            .map(|s| {
                format!(
                    "{:?} {:?} {:?} {:?} {:?}",
                    s.role, s.label, s.value, s.toggled, s.rect
                )
            })
            .collect();
        let clipboard = ui.clipboard.clone();
        let painted = ui.h.output().shapes.clone();
        let app = ui.app();
        State {
            texts: app
                .tabs
                .iter()
                .map(|t| (t.name(), t.doc.text().to_string()))
                .collect(),
            marks: app
                .tabs
                .iter()
                .map(|t| (t.doc.all_marks(), t.doc.bookmarks().collect()))
                .collect(),
            colours: app.tabs.iter().map(|t| t.colour).collect(),
            selection: {
                let tab = &app.tabs[app.active];
                // (Begin/End Select only ticks its entry the first time)
                format!(
                    "{} {:?} {:?}",
                    app.active, tab.doc.sel, tab.view.begin_select
                )
            },
            screen,
            clipboard,
            settings: format!("{:?}", crate::config::snapshot(app)),
            painted,
        }
    }

    fn changes(&self, after: &State) -> Vec<String> {
        let mut out = Vec::new();
        if self.texts != after.texts {
            let of = |s: &State| s.texts.clone();
            let (a, b) = (of(self), of(after));
            if a.len() != b.len() {
                out.push(format!("documents {} -> {}", a.len(), b.len()));
            }
            for (name, text) in &b {
                if !a.iter().any(|(n, t)| n == name && t == text) {
                    let mut text = text.clone();
                    if text.chars().count() > 90 {
                        text = text.chars().take(90).collect::<String>() + "...";
                    }
                    out.push(format!("text of {name}: {text:?}"));
                }
            }
        }
        if self.selection != after.selection {
            out.push("selection".to_string());
        }
        if self.marks != after.marks {
            out.push("marks".to_string());
        }
        if self.colours != after.colours {
            out.push("tab colours".to_string());
        }
        if self.clipboard != after.clipboard {
            out.push(format!("clipboard {:?}", after.clipboard));
        }
        if self.settings != after.settings {
            out.push("settings".to_string());
        }
        if self.screen != after.screen {
            let new = after
                .screen
                .iter()
                .filter(|s| !self.screen.contains(s))
                .count();
            out.push(format!("screen ({new})"));
        }
        let repainted = after
            .painted
            .iter()
            .filter(|s| !self.painted.contains(s))
            .count();
        if repainted > 2 {
            out.push(format!("painted ({repainted})"));
        }
        out
    }
}

/// The paths of the entries of the menu `title` that can be chosen.
pub fn entries_of(title: &str) -> Vec<Vec<String>> {
    let mut ui = sample();
    let all = entries(&mut ui, title);
    all.into_iter()
        .filter(|e| e.enabled)
        .map(|e| e.path)
        .collect()
}

/// A fresh NotepadEX in which the entry at `path` was clicked.
pub fn open_entry(path: &[String], dark: bool) -> Option<Ui> {
    open_entry_sized(path, dark, TALL)
}

pub fn open_entry_sized(path: &[String], dark: bool, size: egui::Vec2) -> Option<Ui> {
    let mut ui = Ui::sized(dark, &files(), size);
    let (label, menu) = path.split_last().unwrap();
    let wanted = plain(std::slice::from_ref(label));
    let list = open(&mut ui, menu);
    let item = list
        .iter()
        .find(|i| i.enabled && plain(std::slice::from_ref(&i.label)) == wanted)?;
    ui.click_at(item.rect.center());
    ui.hover(pos2(size.x - 30.0, size.y - 60.0));
    Some(ui)
}

/// Clicks every entry of the menu `title`, each in a fresh NotepadEX.
fn try_menu(title: &str) {
    let mut problems = Problems::default();
    let mut ui = sample();
    let all = entries(&mut ui, title);
    drop(ui);
    assert!(!all.is_empty(), "the {title} menu is empty");
    for e in &all {
        let name = plain(&e.path);
        let mut cases = CASES.iter().filter(|c| c.entry == name).peekable();
        if cases.peek().is_some() {
            for case in cases {
                try_case(case, e, &mut problems);
            }
            continue;
        }
        if !e.enabled {
            println!("{name}: disabled");
            continue;
        }
        let mut ui = sample();
        let before = State::of(&mut ui);
        let (label, menu) = e.path.split_last().unwrap();
        let list = open(&mut ui, menu);
        let Some(item) = list
            .iter()
            .find(|i| plain(std::slice::from_ref(&i.label)) == plain(std::slice::from_ref(label)))
        else {
            problems.add(format!("{name}: not in its menu the second time"));
            continue;
        };
        ui.click_at(item.rect.center());
        ui.hover(pos2(TALL.x - 300.0, TALL.y - 200.0));
        let ran = take_ran();
        let outside = take_outside();
        let message = ui.message();
        let window = std::mem::take(&mut ui.window);
        let dialogs = ui.dialogs();
        let mut changes = before.changes(&State::of(&mut ui));
        // git answers from its own thread
        let seen = |c: &[String]| {
            !c.is_empty() || !outside.is_empty() || !window.is_empty() || message.is_some()
        };
        for _ in 0..20 {
            if seen(&changes) || nothing_to_see(&name) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            ui.settle();
            changes = before.changes(&State::of(&mut ui));
        }
        close_dialogs(&mut ui);
        println!(
            "{name}: ran {ran:?}; {}; dialogs {dialogs:?}; outside {outside:?}; window {window:?}; says {message:?}",
            changes.join(", ")
        );
        problems.check(!ran.is_empty(), || format!("{name}: no command ran"));
        problems.check(
            !message
                .as_deref()
                .unwrap_or("")
                .contains("not implemented yet"),
            || format!("{name}: {message:?}"),
        );
        problems.check(seen(&changes) || nothing_to_see(&name), || {
            format!("{name}: nothing happened")
        });
    }
    // a case for an entry that is gone tests nothing
    for case in CASES {
        let here = case.entry.starts_with(&format!("{title} > "));
        problems.check(
            !here || all.iter().any(|e| plain(&e.path) == case.entry),
            || format!("no menu entry {}", case.entry),
        );
    }
    problems.finish();
}

macro_rules! menus {
    ($($test:ident $title:literal,)*) => {
        $(#[test]
        #[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
        fn $test() {
            isolated(concat!("menus::", stringify!($test)), || try_menu($title));
        })*
    };
}

menus! {
    file "File",
    edit "Edit",
    search "Search",
    view "View",
    encoding "Encoding",
    language "Language",
    settings "Settings",
    tools "Tools",
    macros "Macro",
    run "Run",
    plugins "NPP Plug-Ins",
    extensions "Zed Extensions",
    agents "Agents",
    window "Window",
    help "?",
}

/// The program starts and draws, its menu bar opens, and the entries of a
/// menu can be read.
#[test]
fn opens_menus() {
    isolated("menus::opens_menus", || {
        let mut ui = Ui::sized(false, &files(), TALL);
        let list = open(&mut ui, &["File".to_string()]);
        for name in ["New", "Save As...", "Exit"] {
            assert!(
                list.iter()
                    .any(|e| plain(std::slice::from_ref(&e.label)) == name),
                "no {name} in {list:?}"
            );
        }
        let picture = ui.picture();
        let first = picture.px[0];
        assert!(picture.px.iter().any(|p| *p != first), "an empty window");
    });
}

/// The menus of Notepad++ plugins and of Zed extensions say which is which.
#[test]
fn plugins_and_extensions_are_named_apart() {
    isolated("menus::plugins_and_extensions_are_named_apart", || {
        for (menu, entry) in [
            ("NPP Plug-Ins", "Plugins Admin..."),
            ("Zed Extensions", "Zed Extensions Manager..."),
        ] {
            let mut ui = sample();
            let list = open(&mut ui, &[menu.to_string()]);
            assert!(
                list.iter().any(|e| e.label == entry),
                "no {entry} in {list:?}"
            );
        }
    });
}

/// Menu entries that are in the palette in another way, or are no commands.
const NOT_IN_PALETTE: &[(&str, &str)] = &[
    ("File > Export Markdown", "a menu, greyed out here"),
    ("File > Recent Folders", "a menu, greyed out here"),
    ("View > Hex Editor", "HEX-Editor: View in HEX"),
    (
        "NPP Plug-Ins > DSpellCheck > Change Current Language > Spell Check Enabled",
        "Spell Check Document Automatically",
    ),
    (
        "NPP Plug-Ins > DSpellCheck > Change Current Language > More Languages...",
        "Manage Dictionaries...",
    ),
    (
        "Zed Extensions > Icon Theme > No extension icon themes installed",
        "says so",
    ),
    ("Zed Extensions > 1 extension(s) installed", "says so"),
];

/// Every command of the menus is in the command palette under the name it
/// has in its menu.
#[test]
fn palette_has_every_menu_command() {
    isolated("menus::palette_has_every_menu_command", || {
        let mut problems = Problems::default();
        let mut ui = sample();
        ui.app().palette.show(">");
        ui.settle();
        ui.app().palette.close();
        ui.settle();
        let titles: Vec<String> = bar(&ui).into_iter().map(|b| b.label).collect();
        for title in titles {
            for e in entries(&mut ui, &title) {
                let name = plain(&e.path);
                // the palette without ">" lists the open documents
                let document = title == "Window" && name.contains(": ");
                if document || NOT_IN_PALETTE.iter().any(|(n, _)| *n == name) {
                    continue;
                }
                let leaf = bare(&plain(&e.path[e.path.len() - 1..]));
                let there = ui.app().palette.commands().any(|p| {
                    let label = bare(&p.label);
                    label.starts_with(&leaf) || label.contains(&format!(": {leaf}"))
                });
                problems.check(there, || format!("{name}: not in the command palette"));
            }
        }
        problems.finish();
    });
}

/// Typing "spell" in the palette finds the spell checker, and running what
/// it finds works.
#[test]
fn palette_finds_the_spell_checker() {
    isolated("menus::palette_finds_the_spell_checker", || {
        let mut ui = sample();
        ui.app().palette.show(">");
        ui.settle();
        ui.type_text("spell");
        let rows = ui.app().palette.rows(&[], 1, &|_| None);
        println!("{:#?}", rows.iter().map(|r| &r.label).collect::<Vec<_>>());
        assert!(rows[0].label.contains("Spell"), "{:?}", rows[0]);
        for name in [
            "Spell Check Document Automatically",
            "Next Misspelling",
            "Manage Dictionaries...",
        ] {
            assert!(
                rows.iter().take(15).any(|r| r.label.ends_with(name)),
                "no {name}"
            );
        }
        ui.app().palette.show(">Spell Check Document Automatically");
        ui.settle();
        let before = ui.app().spell.auto;
        ui.key(Modifiers::NONE, Key::Enter);
        assert_ne!(ui.app().spell.auto, before);
        // it is remembered: first when nothing is typed, and in the history
        ui.app().palette.show(">");
        ui.settle();
        let rows = ui.app().palette.rows(&[], 1, &|_| None);
        assert!(rows[0]
            .label
            .ends_with("Spell Check Document Automatically"));
        assert_eq!(rows[0].detail, "recently used");
        let kept = crate::file_prefs::history_text(&ui.app().file_prefs);
        assert!(
            kept.contains(&format!("palette=1 {}\n", rows[0].label)),
            "{kept}"
        );
    });
}

/// Markdown, which Notepad++ has no entry for, is picked in the palette and
/// in the Language menu.
#[test]
fn markdown_is_a_language_to_pick() {
    isolated("menus::markdown_is_a_language_to_pick", || {
        let mut ui = Ui::sized(true, &files(), egui::vec2(1100.0, 760.0));
        ui.app().new_document();
        ui.settle();
        let language = |ui: &mut Ui| {
            let index = ui.app().active;
            crate::lsp::language_of(ui.app(), index).name
        };
        assert_eq!(language(&mut ui), "normal");
        ui.app().palette.show(">");
        ui.settle();
        ui.type_text("markdown");
        let rows = ui.app().palette.rows(&[], 1, &|_| None);
        assert!(
            rows[0].label.starts_with("Language: ") && rows[0].label.ends_with("Markdown"),
            "{:?}",
            rows.iter().map(|r| &r.label).collect::<Vec<_>>()
        );
        ui.settle();
        ui.shot("palette-markdown");
        ui.key(Modifiers::NONE, Key::Enter);
        assert_eq!(language(&mut ui), "markdown");

        let path = ["Language".to_string(), "K".to_string()];
        let list = open(&mut ui, &path);
        ui.shot("language-menu");
        let kotlin = list.iter().find(|e| e.label == "Kotlin").expect("Kotlin");
        ui.click_at(kotlin.rect.center());
        assert_eq!(language(&mut ui), "kotlin");
    });
}

/// A command's name for comparing: without its dots, in lower case.
fn bare(name: &str) -> String {
    name.trim_end_matches(['.', '…']).trim().to_lowercase()
}
