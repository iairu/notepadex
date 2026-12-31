//! The Help Book: its window, its panel and its tab.

use super::driver::{Seen, Ui};
use super::isolated;
use crate::help::{CMD_HELP, CMD_PANEL, CMD_TAB};
use crate::panels::Panel;
use egui::accesskit::Role;
use egui::{Key, Modifiers};

fn find(ui: &Ui, role: Role, label: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .rfind(|s| s.role == role && (s.label == label || s.value == label))
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let at = find(ui, role, label).unwrap_or_else(|| {
        let all: Vec<_> = ui.seen().into_iter().map(|s| (s.role, s.label)).collect();
        panic!("no {label} in {all:?}")
    });
    ui.click_at(at.rect.center());
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

/// Until the pictures on the page are there.
fn pictures(ui: &mut Ui) {
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(700));
        ui.settle();
    }
}

fn reads(dark: bool) {
    let look = if dark { "-dark" } else { "" };
    let mut ui = Ui::sized(dark, &[], egui::vec2(1360.0, 860.0));
    // the ? menu's first entry, and its key
    ui.key(Modifiers::SHIFT, Key::F1);
    assert!(ui.app().help.window_open);
    pictures(&mut ui);
    ui.shot(&format!("help-window{look}"));
    // a page from the list
    let section = |ui: &Ui| {
        ui.seen()
            .into_iter()
            .find(|s| s.label == "Code")
            .map(|s| s.rect.center())
    };
    let at = section(&ui).expect("the section Code");
    ui.click_at(at);
    assert_eq!(ui.app().help.window.page, "code");
    ui.app()
        .help
        .window
        .open(crate::help::book::guides(), "code/git", None);
    ui.settle();
    pictures(&mut ui);
    ui.shot(&format!("help-page{look}"));
    // Back
    press(&mut ui, Role::Button, "Back");
    assert_eq!(ui.app().help.window.page, "code");
    // Ctrl+F searches it, not the document
    ui.key(Modifiers::COMMAND, Key::F);
    assert!(!ui.app().dialogs.find_open, "Find opened");
    ui.type_text("rebase");
    ui.shot(&format!("help-search{look}"));
    ui.key(Modifiers::NONE, Key::Enter);
    assert_eq!(ui.app().help.window.page, "code/git");
    // from the window to a panel
    press(&mut ui, Role::Button, "Dock as Panel");
    assert!(!ui.app().help.window_open);
    assert!(ui.app().panels.is_open(Panel::Help));
    assert_eq!(ui.app().help.panel.page, "code/git");
    pictures(&mut ui);
    ui.shot(&format!("help-panel{look}"));
    press(&mut ui, Role::Button, "Show the list of pages");
    ui.shot(&format!("help-panel-list{look}"));
    press(&mut ui, Role::Button, "Hide the list of pages");
    // from the panel to a tab
    press(&mut ui, Role::Button, "Move to");
    press(&mut ui, Role::Button, "Open in Tab");
    assert!(!ui.app().panels.is_open(Panel::Help));
    assert_eq!(ui.app().help.tabs.len(), 1);
    let tab = ui.app().tab().id;
    assert_eq!(ui.app().tab().name(), "Help Book");
    assert_eq!(ui.app().help.tabs[&tab].page, "code/git");
    ui.shot(&format!("help-tab{look}"));
    // Find is the book's there, and Save does nothing
    run(&mut ui, crate::resources::cmd::IDM_SEARCH_FIND);
    run(&mut ui, crate::resources::cmd::IDM_FILE_SAVE);
    assert!(!ui.app().dialogs.find_open);
    assert!(super::take_outside().is_empty());
    // its tab is closed as any other
    run(&mut ui, crate::resources::cmd::IDM_FILE_CLOSE);
    assert!(ui.app().help.tabs.is_empty());
    // the panel's command shows and hides it
    run(&mut ui, CMD_PANEL);
    assert!(ui.app().panels.is_open(Panel::Help));
    run(&mut ui, CMD_PANEL);
    assert!(!ui.app().panels.is_open(Panel::Help));
}

/// The book is in the language of the interface, and changes with it.
#[test]
fn speaks_other_languages() {
    isolated("help::speaks_other_languages", || {
        use crate::help::book::{guides, Block};
        let mut wrong = super::Problems::default();
        let mut ui = Ui::sized(false, &[], egui::vec2(1360.0, 860.0));
        ui.key(Modifiers::SHIFT, Key::F1);
        let english = ui.app().help.book_now();
        // (the pages of all 22: help::book::tests::the_translations_are_whole)
        let some = ["de", "hi", "ja", "ru", "zh-TW"];
        for (code, files) in crate::native_lang::texts::FILES {
            if !some.contains(code) {
                continue;
            }
            crate::native_lang::set(Some(files[0]));
            ui.app().help.window.open(guides(), "code/git", None);
            ui.settle();
            let book = ui.app().help.book_now();
            for (own, en) in book.pages.iter().zip(&english.pages) {
                wrong.check(own.description != en.description, || {
                    format!("{code}: {} is in English", en.key)
                });
            }
            let page = |key: &str| &book.pages[book.find(key).unwrap()];
            let title = &page("code/git").title;
            wrong.check(find(&ui, Role::Label, title).is_some(), || {
                format!("{code}: {title:?} is not shown")
            });
            let drawn = page("code/git").blocks.iter().find_map(|b| match b {
                Block::Text(l) => Some(crate::help::book::line_text(l)),
                _ => None,
            });
            wrong.check(find(&ui, Role::Label, &drawn.unwrap()).is_some(), || {
                format!("{code}: the page is not shown")
            });
            // the ids are those of the website, which links have
            for key in ["shortcuts", "commands", "settings"] {
                let key = format!("reference/{key}");
                let ids = |book: &crate::help::book::Book| -> Vec<String> {
                    let page = &book.pages[book.find(&key).unwrap()];
                    page.headings().map(|h| h.1.to_string()).collect()
                };
                wrong.check(ids(&book) == ids(&english), || {
                    format!("{code}: {key} has other headings")
                });
            }
            ui.shot(&format!("help-{code}"));
            for key in ["reference/settings", "reference/commands"] {
                ui.app().help.window.open(&book, key, None);
                ui.settle();
                ui.shot(&format!("help-{code}-{}", key.replace('/', "-")));
            }
        }
        // a language without the documentation, and English again
        for file in ["danish.xml", "english.xml"] {
            crate::native_lang::set(Some(file));
            ui.settle();
            let book = ui.app().help.book_now();
            wrong.check(book.pages[1].title == english.pages[1].title, || {
                format!("{file}: not in English")
            });
        }
        wrong.finish();
    });
}

/// The frame in which Back is clicked still draws the page that is left: its
/// tables must not be measured as those of the other one.
#[test]
fn back_between_pages_with_tables() {
    isolated("help::back_between_pages_with_tables", || {
        use crate::help::book::{guides, Block};
        let mut ui = Ui::sized(false, &[], egui::vec2(1360.0, 860.0));
        ui.key(Modifiers::SHIFT, Key::F1);
        let has_table = |b: &Block| matches!(b, Block::Table { .. });
        let pages = guides().pages.iter();
        let pages: Vec<&str> = pages
            .filter(|p| p.blocks.iter().any(has_table))
            .map(|p| p.key.as_str())
            .take(20)
            .collect();
        assert!(pages.len() > 5);
        for page in &pages {
            ui.app().help.window.open(guides(), page, None);
        }
        for page in pages.iter().rev().skip(1) {
            press(&mut ui, Role::Button, "Back");
            assert_eq!(ui.app().help.window.page, *page);
        }
    });
}

#[test]
fn reads_in_light() {
    isolated("help::reads_in_light", || reads(false));
}

#[test]
fn reads_in_dark() {
    isolated("help::reads_in_dark", || reads(true));
}

/// Code that wraps in a narrow table makes its row higher: no cell is drawn
/// over another one.
#[test]
fn cells_do_not_overlap() {
    isolated("help::cells_do_not_overlap", || {
        let mut wrong = super::Problems::default();
        let mut ui = Ui::sized(true, &[], egui::vec2(1360.0, 1600.0));
        run(&mut ui, CMD_PANEL);
        let book = ui.app().help.book_now();
        for key in ["getting-started/command-line", "reference/shortcuts"] {
            for zoom in [1.0, 0.83, 1.4] {
                let view = &mut ui.app().help.panel;
                view.zoom = zoom;
                view.open(&book, key, None);
                ui.settle();
                ui.shot(&format!("help-cells-{}-{zoom}", key.replace('/', "-")));
                let all = ui.seen();
                let cells: Vec<&Seen> = all
                    .iter()
                    // (the status bar is at the bottom)
                    .filter(|s| s.role == Role::Label && s.rect.left() > 900.0)
                    .filter(|s| !(1575.0..1600.0).contains(&s.rect.top()))
                    .collect();
                wrong.check(cells.len() > 10, || format!("{key}: no table"));
                for (i, a) in cells.iter().enumerate() {
                    for b in &cells[i + 1..] {
                        let both = a.rect.intersect(b.rect);
                        wrong.check(both.width() < 1.0 || both.height() < 1.0, || {
                            format!("{key} at {zoom}: {a:?} over {b:?}")
                        });
                    }
                }
            }
        }
        wrong.finish();
    });
}

/// Every page is drawn, wide and narrow, to its end.
#[test]
fn draws_every_page() {
    isolated("help::draws_every_page", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(1360.0, 860.0));
        run(&mut ui, CMD_TAB);
        run(&mut ui, CMD_PANEL);
        let tab = ui.app().tab().id;
        let book = ui.app().help.book_now();
        for p in &book.pages {
            let last = p.headings().last().map(|h| h.1.to_string());
            let help = &mut ui.app().help;
            let view = help.tabs.get_mut(&tab).unwrap();
            view.open(&book, &p.key, None);
            help.panel.open(&book, &p.key, None);
            ui.frame();
            assert_eq!(ui.app().help.panel.page, p.key);
            assert!(find(&ui, Role::Label, &p.title).is_some(), "{}", p.key);
            if let Some(a) = last {
                ui.app().help.panel.open(&book, &p.key, Some(&a));
                ui.frame();
                ui.frame();
            }
        }
    });
}

/// A setting in the reference opens Preferences there.
#[test]
fn opens_a_setting() {
    isolated("help::opens_a_setting", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(1360.0, 860.0));
        run(&mut ui, CMD_HELP);
        let book = ui.app().help.book_now();
        let window = &mut ui.app().help.window;
        window.open(&book, "reference/shortcuts", None);
        ui.settle();
        ui.shot("help-shortcuts");
        ui.app().help.window.open(&book, "reference/settings", None);
        ui.settle();
        ui.shot("help-settings");
        let link = ui
            .seen()
            .into_iter()
            .find(|s| s.role == Role::Link && s.rect.top() > 260.0)
            .expect("a setting");
        ui.click_at(link.rect.center());
        assert!(ui.app().dialogs.preferences_open);
    });
}

/// A page of the Reference chapter as a page of website/content/docs/en:
/// `intro` instead of the program's, which is about the reader's own keys.
#[cfg(target_os = "linux")]
fn website_page(page: &crate::help::book::Page, front: &str, intro: &str) -> String {
    use crate::help::book::{Block, Line};
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    fn line(l: &Line) -> String {
        l.iter()
            .map(|s| match s.kbd {
                true => format!("<kbd>{}</kbd>", esc(&s.text)),
                false => esc(&s.text),
            })
            .collect()
    }
    fn write(b: &Block, out: &mut String) {
        match b {
            Block::Heading { text, .. } => out.push_str(&format!("\n<h2>{}</h2>\n", line(text))),
            Block::Text(l) => out.push_str(&format!("<p>{}</p>\n", line(l))),
            Block::List { items, .. } => {
                out.push_str("<ul>\n");
                for i in items {
                    let [Block::Text(l)] = i.as_slice() else {
                        panic!("{i:?}")
                    };
                    out.push_str(&format!("<li>{}</li>\n", line(l)));
                }
                out.push_str("</ul>\n");
            }
            Block::Table { head, rows } => {
                let row = |cells: &[Line], tag: &str| -> String {
                    let cells: String = cells
                        .iter()
                        .map(|c| format!("<{tag}>{}</{tag}>", line(c)))
                        .collect();
                    format!("<tr>{cells}</tr>")
                };
                out.push_str(&format!("<table>\n<thead>{}</thead>\n", row(head, "th")));
                out.push_str("<tbody>\n");
                for r in rows {
                    out.push_str(&format!("{}\n", row(r, "td")));
                }
                out.push_str("</tbody>\n</table>\n");
            }
            _ => panic!("{b:?}"),
        }
    }
    let mut out = format!("<!--\ntitle: {}\n{front}\n-->\n{intro}\n", page.title);
    let body = page
        .blocks
        .iter()
        .skip_while(|b| !matches!(b, Block::Heading { .. }));
    for b in body {
        write(b, &mut out);
    }
    out
}

/// The website has the Reference chapter too, written by this test with
/// `NOTEPADEX_WRITE_REFERENCE=1`. Without it the test finds out when a
/// command, a key or a setting has changed since.
#[cfg(target_os = "linux")]
#[test]
fn website_reference() {
    isolated("help::website_reference", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(800.0, 600.0));
        let mut book = crate::help::book::Book::default();
        crate::help::reference::add(ui.app(), &mut book);
        let docs =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../website/content/docs/en");
        let mut stale = Vec::new();
        for (key, front, intro) in [
        (
            "reference/shortcuts",
            "nav: Keyboard shortcuts\nseo: All keyboard shortcuts\ndescription: Every keyboard \
             shortcut NotepadEX starts with, by menu, and the keys for moving and editing in the \
             text. All of them can be changed.",
            "<p>These are the keys NotepadEX starts with. You can change every one of them in \
             <b>Settings &gt; Shortcut Mapper</b>; the guide <a \
             href=\"/docs/customize/keyboard-shortcuts/\">Keyboard shortcuts</a> explains how. The \
             <a href=\"/docs/help/help-book/\">Help Book</a> in the program lists them as you have \
             set them.</p>",
        ),
        (
            "reference/commands",
            "nav: Menus and commands\nseo: All menus and commands\ndescription: Every command of \
             the NotepadEX menus and the command palette, by menu, with the keyboard shortcut it \
             starts with.",
            "<p>Every command, by its menu. The <a \
             href=\"/docs/customize/title-bar-and-palette/\">command palette</a> \
             (<kbd>Ctrl+Shift+P</kbd>) finds and runs each of them by its name. Some are only on \
             one system, or not in the web app.</p>",
        ),
        (
            "reference/settings",
            "nav: Settings\nseo: All settings\ndescription: Every setting of NotepadEX's \
             Preferences, listed by the page it is on, from the toolbar and tabs to searching, \
             backup and dark mode.",
            "<p>Every setting of <b>Settings &gt; Preferences</b>, by its page. To go to one, type \
             its name in the search field of Preferences or in the <a \
             href=\"/docs/customize/title-bar-and-palette/\">command palette</a>.</p>",
        ),
    ] {
        let page = &book.pages[book.find(key).expect(key)];
        let new = website_page(page, front, intro);
        let file = docs.join(format!("{key}.html"));
        if std::env::var_os("NOTEPADEX_WRITE_REFERENCE").is_some() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, &new).unwrap();
        }
        if std::fs::read_to_string(&file).unwrap_or_default() != new {
            stale.push(key);
        }
    }
        assert!(
            stale.is_empty(),
            "{stale:?} of the website are out of date. Write them again: \
         NOTEPADEX_WRITE_REFERENCE=1 cargo test -p notepadex website_reference"
        );
    });
}
