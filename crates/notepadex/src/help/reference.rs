//! The last section of the Help Book, made from the program as it runs:
//! every key as the Shortcut Mapper has it now, every command of the menus
//! and the command palette, and every setting of Preferences, each a link
//! to it. In the language of the interface, with the names the menus have.

use super::book::{slug, Block, Book, Line, Page, Span, REFERENCE};
use crate::app::App;
use crate::dialogs::PREFERENCE_PAGES;
use crate::native_lang::{self, english_name, without_key};
use crate::resources::{self, cmd};
use crate::shortcuts::shown;
use nex_rc::MenuItem;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

const TITLE: &str = "Reference";

/// Changes when a key or the language does.
pub fn signature(app: &App) -> u64 {
    // (a sum: the map has no order)
    let one = |x: &dyn Fn(&mut DefaultHasher)| {
        let mut h = DefaultHasher::new();
        x(&mut h);
        h.finish()
    };
    let mut sum = 1 + app.go_to_file_key() as u64;
    sum = sum.wrapping_add(one(&|h| native_lang::current_file().hash(h)));
    for (id, text) in &app.shortcut_text {
        sum = sum.wrapping_add(one(&|h| (id, text).hash(h)));
    }
    for i in 0..crate::shortcuts::SCINTILLA_KEYS.len() {
        for k in app.scintilla_keys.keys(i) {
            sum = sum.wrapping_add(one(&|h| (i, crate::shortcuts::label(&k)).hash(h)));
        }
    }
    sum
}

fn text(s: &str) -> Line {
    vec![Span {
        text: s.into(),
        ..Default::default()
    }]
}

fn link(s: &str, href: String) -> Line {
    vec![Span {
        text: s.into(),
        link: Some(href),
        ..Default::default()
    }]
}

fn keys(s: &str) -> Line {
    if s.is_empty() {
        return Vec::new();
    }
    vec![Span {
        text: s.into(),
        kbd: true,
        ..Default::default()
    }]
}

/// The id comes from the English text, as on the website.
fn heading(english: &str, shown: &str) -> Block {
    Block::Heading {
        level: 2,
        id: slug(english),
        text: text(shown),
    }
}

fn paragraph(s: &str) -> Block {
    Block::Text(text(s))
}

fn page(key: &str, title: &str, description: &str, blocks: Vec<Block>) -> Page {
    let (title, description) = (native_lang::ui(title), native_lang::ui(description));
    Page::new(key, &title, &description, blocks)
}

fn table(head: &[&str], rows: Vec<Vec<Line>>) -> Block {
    Block::Table {
        head: head.iter().map(|h| text(&native_lang::ui(h))).collect(),
        rows,
    }
}

/// A menu entry's name without the mnemonic's `&` and the key after a tab.
fn plain(name: &str) -> String {
    let name = english_name(name);
    let name = name.split('\t').next().unwrap_or(name);
    nex_rc::strip_mnemonic(name)
}

/// A menu's name in the language of the interface.
fn popup(name: &str) -> String {
    without_key(&native_lang::popup(name))
}

/// The same of a command in a menu.
fn command(id: i32, name: &str) -> String {
    let name = name.split('\t').next().unwrap_or(name);
    let shown = native_lang::command(id, name);
    without_key(shown.split('\t').next().unwrap_or(&shown))
}

/// A command: where it is, its name and its id.
struct Command {
    path: String,
    name: String,
    id: i32,
}

/// The commands of a menu.
struct Menu {
    english: String,
    title: String,
    list: Vec<Command>,
}

/// The commands by the menu they are in, those of the palette after them.
fn commands() -> Vec<Menu> {
    fn walk(items: &[MenuItem], path: &str, seen: &mut HashSet<i32>, out: &mut Vec<Command>) {
        for i in items {
            match i {
                MenuItem::Item { text, id, .. } => {
                    let name = plain(text);
                    if *id != 0 && !name.is_empty() && seen.insert(*id) {
                        out.push(Command {
                            path: path.into(),
                            name: command(*id, text),
                            id: *id,
                        });
                    }
                }
                MenuItem::Popup { text, items } => {
                    let name = popup(text);
                    let path = if path.is_empty() {
                        name
                    } else {
                        format!("{path} > {name}")
                    };
                    walk(items, &path, seen, out);
                }
                MenuItem::Separator => {}
            }
        }
    }
    let mut seen = HashSet::new();
    let mut out: Vec<Menu> = Vec::new();
    for item in &resources::menu("IDR_M30_MENU").items {
        let MenuItem::Popup { text, items } = item else {
            continue;
        };
        let english = plain(text);
        // the languages are listed in the guides, and "▼" is the tabs
        if english == "Language" || !english.chars().any(|c| c.is_alphanumeric() || c == '?') {
            continue;
        }
        let mut list = Vec::new();
        walk(items, "", &mut seen, &mut list);
        let title = match english.as_str() {
            "?" => native_lang::ui(HELP_MENU).into_owned(),
            _ => popup(text),
        };
        out.push(Menu {
            english,
            title,
            list,
        });
    }
    for (id, _, name, category) in crate::shortcuts::extra_commands() {
        if !seen.insert(id) {
            continue;
        }
        let command = Command {
            path: String::new(),
            name: native_lang::name(&name).into_owned(),
            id,
        };
        let category = if category.is_empty() {
            "Other commands".into()
        } else {
            category
        };
        match out.iter_mut().find(|m| m.english == category) {
            Some(m) => m.list.push(command),
            None => out.push(Menu {
                title: native_lang::ui(&category).into_owned(),
                english: category,
                list: vec![command],
            }),
        }
    }
    out.retain(|m| !m.list.is_empty());
    out
}

fn key_of(app: &App, id: i32) -> String {
    let key = app.shortcut_text.get(&id).map_or("", String::as_str);
    // Ctrl+P is Go to File's while the palette is on, and Print's otherwise
    match id {
        cmd::IDM_FILE_PRINT if key == shown("Ctrl+P") && app.go_to_file_key() => String::new(),
        crate::file_finder::CMD_GO_TO_FILE if app.go_to_file_key() => shown("Ctrl+P"),
        _ => key.to_string(),
    }
}

/// "SCI_LINEDELETE" as words.
fn scintilla_name(name: &str) -> String {
    name.trim_start_matches("SCI_").to_string()
}

fn shortcuts(app: &App, commands: &[Menu]) -> Page {
    let mapper = crate::shortcuts::key_of(app, cmd::IDM_SETTING_SHORTCUT_MAPPER)
        .map(|k| format!(" ({})", crate::shortcuts::label(&k)))
        .unwrap_or_default();
    let mut blocks = vec![
        paragraph(&crate::said!(
            "Every key as it is set now, your own changes included. Change them in \
             Settings > Shortcut Mapper{mapper}."
        )),
        Block::Text(vec![
            Span {
                text: native_lang::ui("The guide ").into(),
                ..Default::default()
            },
            Span {
                text: native_lang::ui("Keyboard shortcuts").into(),
                link: Some("/docs/customize/keyboard-shortcuts/".into()),
                ..Default::default()
            },
            Span {
                text: native_lang::ui(" explains how.").into(),
                ..Default::default()
            },
        ]),
    ];
    for menu in commands {
        let rows: Vec<Vec<Line>> = menu
            .list
            .iter()
            .filter(|c| !key_of(app, c.id).is_empty())
            .map(|c| vec![text(&c.name), keys(&key_of(app, c.id))])
            .collect();
        if !rows.is_empty() {
            blocks.push(menu_heading(menu));
            blocks.push(table(&["Command", "Keys"], rows));
        }
    }
    let rows: Vec<Vec<Line>> = crate::shortcuts::SCINTILLA_KEYS
        .iter()
        .enumerate()
        .filter_map(|(i, (name, _, _))| {
            let list = app.scintilla_keys.keys(i);
            let mut line = Line::new();
            for k in &list {
                if !line.is_empty() {
                    line.extend(text("  "));
                }
                line.extend(keys(&crate::shortcuts::label(k)));
            }
            (!line.is_empty()).then(|| vec![text(&scintilla_name(name)), line])
        })
        .collect();
    let title = "Moving and editing in the text";
    blocks.push(heading(title, &native_lang::ui(title)));
    blocks.push(paragraph(&native_lang::ui(
        "The keys of the text editor itself, by the names the Shortcut Mapper's Scintilla \
         Commands tab gives them.",
    )));
    blocks.push(table(&["Command", "Keys"], rows));
    page(
        "reference/shortcuts",
        "All keyboard shortcuts",
        "Every key as it is set now, your own changes included.",
        blocks,
    )
}

const HELP_MENU: &str = "Help (the ? menu)";

fn menu_heading(menu: &Menu) -> Block {
    let english = match menu.english.as_str() {
        "?" => HELP_MENU,
        title => title,
    };
    heading(english, &menu.title)
}

fn menus(app: &App, commands: &[Menu]) -> Page {
    let palette = crate::shortcuts::label(&egui::KeyboardShortcut::new(
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        egui::Key::P,
    ));
    let mut intro = text(&native_lang::ui(
        "Every command, by its menu. The command palette (",
    ));
    intro.extend(keys(&palette));
    intro.extend(text(&native_lang::ui(
        ") finds and runs each of them by its name.",
    )));
    let mut blocks = vec![Block::Text(intro)];
    for menu in commands {
        blocks.push(menu_heading(menu));
        let rows = menu
            .list
            .iter()
            .map(|c| {
                let name = if c.path.is_empty() {
                    c.name.clone()
                } else {
                    format!("{} > {}", c.path, c.name)
                };
                vec![text(&name), keys(&key_of(app, c.id))]
            })
            .collect();
        blocks.push(table(&["Command", "Keys"], rows));
    }
    page(
        "reference/commands",
        "All menus and commands",
        "Every command of the menus and the command palette, with its key.",
        blocks,
    )
}

/// "Caret Settings: Blink rate (slider)" as Preferences has it in the language
/// of the interface: each part is a text of its page.
fn setting(dlg: &nex_rc::Dialog, label: &str) -> String {
    if native_lang::current().is_none() {
        return native_lang::keys(label, label.into()).into_owned();
    }
    let part = |part: &str| -> Option<String> {
        let own = dlg.controls.iter().find_map(|c| {
            // (the first letter of a label is a capital one there)
            if !crate::dialogs::caption(&c.text).eq_ignore_ascii_case(part) {
                return None;
            }
            let shown = native_lang::control(&dlg.name, c.id, &c.text);
            let shown = crate::dialogs::caption(&without_key(&shown));
            (!shown.is_empty() && !shown.eq_ignore_ascii_case(part)).then_some(shown)
        });
        own.or_else(|| {
            let shown = native_lang::name(part);
            (shown != part).then(|| shown.into_owned())
        })
    };
    // what kind of control it is, is said in English only
    let kinds = [" (field)", " (list)", " (slider)", " (button)"];
    let mut rest = kinds
        .iter()
        .find_map(|k| label.strip_suffix(k))
        .unwrap_or(label);
    let mut shown = Vec::new();
    loop {
        // (a name can have a colon too: "Fluent UI: small")
        if let Some(whole) = part(rest) {
            shown.push(whole);
            break;
        }
        let Some((group, name)) = rest.split_once(": ") else {
            shown.push(rest.to_string());
            break;
        };
        shown.push(part(group).unwrap_or_else(|| group.to_string()));
        rest = name;
    }
    shown.join(": ")
}

fn settings() -> Page {
    let mut blocks = vec![paragraph(&native_lang::ui(
        "Every setting of Settings > Preferences, by its page. Click one to open Preferences \
         there.",
    ))];
    let all = crate::dialogs::preference_settings();
    for (i, (title, dialog)) in PREFERENCE_PAGES.iter().enumerate() {
        let start = format!("Preferences: {title}: ");
        let items: Vec<Vec<Block>> = all
            .iter()
            .filter(|(page, _, _)| *page == i)
            .map(|(page, key, label)| {
                let label = label.strip_prefix(&start).unwrap_or(label);
                let label = setting(resources::dialog(dialog), label);
                vec![Block::Text(link(&label, format!("setting:{page}:{key}")))]
            })
            .collect();
        if !items.is_empty() {
            blocks.push(heading(title, &native_lang::title(title)));
            blocks.push(Block::List {
                ordered: false,
                items,
            });
        }
    }
    page(
        "reference/settings",
        "All settings",
        "Every setting of Preferences; click one to open it.",
        blocks,
    )
}

pub fn add(app: &App, book: &mut Book) {
    let commands = commands();
    let pages = [shortcuts(app, &commands), menus(app, &commands), settings()];
    let cards = pages
        .iter()
        .map(|p| {
            let href = format!("/docs/{}/", p.key);
            (href, p.title.clone(), p.description.clone())
        })
        .collect();
    let first = page(
        REFERENCE,
        TITLE,
        "Keys, commands and settings, as this copy of NotepadEX has them.",
        vec![
            paragraph(&native_lang::ui(
                "These pages are made from the program itself, so they always match the version \
                 you run and the keys you set.",
            )),
            Block::Cards(cards),
        ],
    );
    let title = first.title.clone();
    book.push(&title, std::iter::once(first).chain(pages).collect());
}
