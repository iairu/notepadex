//! The interface in another language: a text that has a translation is not
//! shown in English.
//!
//! Everything is opened in English, and the language changed then, as in
//! Preferences. `NOTEPADEX_UNTRANSLATED=file` also writes down the texts that
//! are in no translation, to look for forgotten ones among names and files.

use super::driver::Ui;
use super::menus::{entries_of, open_entry, open_entry_sized, plain};
use super::{isolated, Problems};
use crate::prefs_styles::Style;
use egui::accesskit::Role;
use egui::epaint::Shape;
use std::collections::BTreeSet;

fn drawn(shape: &Shape, out: &mut BTreeSet<String>) {
    match shape {
        Shape::Text(t) => {
            out.insert(t.galley.text().trim().to_string());
        }
        Shape::Vec(all) => all.iter().for_each(|s| drawn(s, out)),
        _ => {}
    }
}

/// The texts on the screen, but not those of the user: the names of files,
/// the text of a document.
fn on_screen(ui: &Ui) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for s in &ui.h.output().shapes {
        drawn(&s.shape, &mut out);
    }
    out.retain(|t| t.chars().any(char::is_alphabetic));
    out
}

/// Names of files, and what is in the documents that are opened: English in
/// every language.
const NAMES: &[&str] = &[
    "Actor",
    "Class",
    "Daily note",
    "Daily notes",
    "Default",
    "Done",
    // (the name of the language, in the list of them)
    "English",
    "Header",
    "In progress",
    "Interface",
    "Line",
    "Note",
    "Package",
    "Profile",
    "To do",
    "Trim Trailing Space and Save",
    // (Notepad++'s own translation has it in another way)
    "Windows (CR LF)",
];

/// Looks at the screen in German.
fn check(ui: &mut Ui, what: &str, problems: &mut Problems, unknown: &mut BTreeSet<String>) {
    crate::native_lang::set(Some("german.xml"));
    ui.settle();
    look(ui, what, problems, unknown);
    crate::native_lang::set(None);
    ui.settle();
}

/// Looks at the screen, which is in German already.
fn look(ui: &Ui, what: &str, problems: &mut Problems, unknown: &mut BTreeSet<String>) {
    for t in on_screen(ui) {
        let translation = crate::native_lang::texts::exact(&t);
        if NAMES.contains(&t.as_str()) || t.ends_with(".md") {
            continue;
        }
        match translation {
            Some(german) => problems.check(*german == *t || german.contains(&t), || {
                format!("{what}: {t:?} is not {german:?}")
            }),
            None if !crate::native_lang::texts::is_translation(&t) => {
                unknown.insert(format!("{what}: {t:?}"));
            }
            None => {}
        }
    }
}

fn finish(problems: Problems, unknown: BTreeSet<String>) {
    if let Some(file) = std::env::var_os("NOTEPADEX_UNTRANSLATED") {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(file)
            .unwrap();
        for u in unknown {
            writeln!(f, "{u}").unwrap();
        }
    }
    problems.finish();
}

/// The window, and what each entry of the menu `title` opens.
fn try_menu(title: &str) {
    let (mut problems, mut unknown) = (Problems::default(), BTreeSet::new());
    for e in entries_of(title) {
        if let Some(mut ui) = open_entry(&e, false) {
            check(&mut ui, &plain(&e), &mut problems, &mut unknown);
        }
    }
    finish(problems, unknown);
}

macro_rules! menus {
    ($($test:ident $title:literal,)*) => {
        $(#[test]
        #[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
        fn $test() {
            isolated(concat!("languages::", stringify!($test)), || try_menu($title));
        })*
    };
}

menus! {
    file "File",
    edit "Edit",
    search "Search",
    view "View",
    settings "Settings",
    tools "Tools",
    macros "Macro",
    run "Run",
    plugins "Plugins",
    extensions "Zed Extensions",
    agents "Agents",
    window "Window",
    help "?",
}

/// The window, a menu and Preferences in each language of the website, to
/// look at (`NOTEPADEX_SHOTS=folder`).
#[test]
#[ignore = "takes minutes, and only makes pictures"]
fn pictures() {
    isolated("languages::pictures", || {
        let settings = entries_of("Settings");
        let entry = settings
            .iter()
            .find(|e| plain(e).ends_with("Preferences..."))
            .expect("Settings > Preferences...");
        let mut ui = open_entry_sized(entry, false, egui::vec2(1100.0, 700.0)).unwrap();
        for (code, files) in crate::native_lang::texts::FILES {
            crate::native_lang::set(Some(files[0]));
            // the font of its script is looked for by a thread
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                ui.settle();
            }
            ui.shot(&format!("language {code}"));
            for style in [Style::Zed, Style::VsCode] {
                ui.app().prefs_style.style = style;
                ui.settle();
                ui.shot(&format!("language {code} {style:?}"));
            }
            ui.app().prefs_style.style = Style::Npp;
        }
        crate::native_lang::set(None);
    });
}

/// Every page of Preferences.
#[test]
fn preferences() {
    isolated("languages::preferences", || {
        let (mut problems, mut unknown) = (Problems::default(), BTreeSet::new());
        let settings = entries_of("Settings");
        let entry = settings
            .iter()
            .find(|e| plain(e).ends_with("Preferences..."))
            .expect("Settings > Preferences...");
        let mut ui = open_entry_sized(entry, false, egui::vec2(1100.0, 1600.0)).unwrap();
        let pages: Vec<_> = ui
            .seen()
            .into_iter()
            .filter(|s| s.dialog.is_some() && s.role == Role::ListItem)
            .collect();
        assert!(pages.len() > 20, "{} pages", pages.len());
        for p in &pages {
            ui.click_at(p.rect.center());
            check(&mut ui, &p.label, &mut problems, &mut unknown);
        }
        finish(problems, unknown);
    });
}

/// Every setting in the style of Zed or of VS Code.
fn styled(style: Style) {
    let (mut problems, mut unknown) = (Problems::default(), BTreeSet::new());
    let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 1600.0));
    crate::native_lang::set(Some("german.xml"));
    ui.app().prefs_style.style = style;
    ui.app().dialogs.preferences_open = true;
    ui.settle();
    // (several are in sight at once)
    for n in (0..crate::prefs_styles::items::all().len()).step_by(5) {
        ui.app().prefs_style.show_item(n, 0.0);
        ui.settle();
        if n % 50 == 0 {
            ui.shot(&format!("german-{style:?}-{n}"));
        }
        let what = format!("{style:?} {n}");
        look(&ui, &what, &mut problems, &mut unknown);
    }
    crate::native_lang::set(None);
    finish(problems, unknown);
}

#[test]
fn preferences_as_in_zed() {
    isolated("languages::preferences_as_in_zed", || {
        styled(Style::Zed);
    });
}

#[test]
fn preferences_as_in_vs_code() {
    isolated("languages::preferences_as_in_vs_code", || {
        styled(Style::VsCode);
    });
}
