//! General > Menu > Auto-hide and Focus on Alt press, Keyboard Focus, and
//! Title Bar > Command Palette > Move to an icon.

use super::driver::Ui;
use crate::window_prefs as prefs;
use egui::{pos2, vec2, Event, Id, Key, Modifiers, Rect};

fn open() -> Ui {
    let file = super::work_dir().join("note.txt");
    std::fs::write(&file, "some text\n".repeat(60)).unwrap();
    let mut ui = Ui::sized(true, &[file], vec2(1100.0, 700.0));
    ui.click_at(pos2(500.0, 330.0));
    ui
}

fn set(ui: &mut Ui, page: &str, id: &str, on: bool) {
    let page = ui.app().dialogs.preference_page_mut(page);
    page.set_checked(id, on);
    ui.settle();
}

fn place(ui: &Ui, label: &str) -> Option<Rect> {
    let seen = ui.seen();
    seen.iter().find(|s| s.label == label).map(|s| s.rect)
}

/// Rests for a second.
fn rest(ui: &mut Ui) {
    for _ in 0..4 {
        ui.frame();
    }
    ui.settle();
}

/// Alt goes down and up again; with `other` in between.
fn alt(ui: &mut Ui, other: Option<Key>) {
    fn press(ui: &mut Ui, key: Key, pressed: bool) {
        ui.h.event(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::ALT,
        });
    }
    press(ui, Key::AltLeft, true);
    ui.h.event(Event::ModifiersChanged(Modifiers::ALT));
    ui.frame();
    if let Some(key) = other {
        press(ui, key, true);
        ui.frame();
        press(ui, key, false);
        ui.frame();
    }
    ui.frame();
    press(ui, Key::AltLeft, false);
    ui.h.event(Event::ModifiersChanged(Modifiers::NONE));
    ui.settle();
}

fn in_editor(ui: &mut Ui) -> bool {
    let id = Id::unique(("editor", ui.app().tab().id));
    ui.h.ctx.memory(|m| m.has_focus(id))
}

fn focused(ui: &Ui) -> Option<Id> {
    ui.h.ctx.memory(|m| m.focused())
}

/// The bar goes with its menu open: what is typed next is for the text.
#[test]
fn typing_after_distraction_free_mode() {
    super::isolated("menu_bar::typing_after_distraction_free_mode", || {
        let mut ui = open();
        ui.key(Modifiers::CTRL, Key::Home);
        for label in ["View", "Distraction Free Mode"] {
            let at = place(&ui, label).expect(label).center();
            ui.click_at(at);
        }
        assert!(ui.app().modes.distraction_free);
        assert!(place(&ui, "View").is_none(), "the bar is still there");
        ui.type_text("typed ");
        let text = ui.app().doc().text();
        assert!(text.starts_with("typed some text"), "{:?}", &text[..20]);
    });
}

#[test]
fn hides_itself() {
    super::isolated("menu_bar::hides_itself", || {
        let mut ui = open();
        assert!(place(&ui, "File").is_some());
        set(&mut ui, prefs::GENERAL, prefs::AUTO_HIDE_MENU, true);
        rest(&mut ui);
        assert!(place(&ui, "File").is_none(), "still there");
        let area = ui.app().tab().view.screen_rect.unwrap();

        // over the window's own buttons it stays away
        ui.hover(pos2(1080.0, 10.0));
        rest(&mut ui);
        assert!(place(&ui, "File").is_none(), "over Close");

        ui.hover(pos2(150.0, 10.0));
        rest(&mut ui);
        let file = place(&ui, "File").expect("shown at the top");
        ui.shot("auto-hide");
        // the text did not move
        assert_eq!(ui.app().tab().view.screen_rect, Some(area));

        // it stays while a menu is open, wherever the pointer goes
        ui.click_at(file.center());
        let new = place(&ui, "New Canvas")
            .or(place(&ui, "New"))
            .expect("open");
        ui.hover(new.center() + vec2(0.0, 200.0));
        rest(&mut ui);
        assert!(place(&ui, "File").is_some(), "gone with its menu open");
        ui.key(Modifiers::NONE, Key::Escape);
        ui.hover(pos2(500.0, 500.0));
        rest(&mut ui);
        assert!(place(&ui, "File").is_none(), "did not hide again");

        // Alt shows it, a click elsewhere hides it
        alt(&mut ui, None);
        rest(&mut ui);
        assert!(place(&ui, "File").is_some(), "Alt");
        ui.click_at(pos2(500.0, 400.0));
        rest(&mut ui);
        assert!(place(&ui, "File").is_none(), "a click");
        // a command chosen hides it
        ui.key(Modifiers::NONE, Key::F10);
        let edit = place(&ui, "Edit").expect("F10");
        ui.click_at(edit.center());
        let all = place(&ui, "Select All").expect("open");
        ui.click_at(all.center());
        ui.hover(pos2(500.0, 400.0));
        rest(&mut ui);
        assert!(!ui.app().doc().sel.is_empty());
        assert!(place(&ui, "File").is_none(), "after a command");

        // the system's title bar: the top edge
        set(&mut ui, prefs::TITLE_BAR, prefs::NATIVE_TITLEBAR, true);
        ui.hover(pos2(300.0, 20.0));
        rest(&mut ui);
        assert!(place(&ui, "File").is_none(), "below the edge");
        ui.hover(pos2(300.0, 1.0));
        rest(&mut ui);
        assert!(place(&ui, "File").is_some(), "at the edge");
    });
}

#[test]
fn alt_focuses_it() {
    super::isolated("menu_bar::alt_focuses_it", || {
        let mut ui = open();
        alt(&mut ui, None);
        assert!(in_editor(&mut ui), "off by default");
        set(&mut ui, prefs::GENERAL, prefs::ALT_FOCUSES_MENU, true);

        // only alone
        alt(&mut ui, Some(Key::F9));
        assert!(in_editor(&mut ui), "with a key");

        alt(&mut ui, None);
        assert!(!in_editor(&mut ui), "Alt");
        ui.shot("alt-focus");
        // again, and Escape: back in the text
        alt(&mut ui, None);
        assert!(in_editor(&mut ui), "Alt twice");
        alt(&mut ui, None);
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(in_editor(&mut ui), "Escape");

        let text = ui.text();
        // along the bar without a menu, then down into Search
        alt(&mut ui, None);
        ui.key(Modifiers::NONE, Key::ArrowRight);
        ui.key(Modifiers::NONE, Key::ArrowRight);
        ui.key(Modifiers::NONE, Key::ArrowDown);
        rest(&mut ui);
        ui.shot("alt-open");
        assert!(place(&ui, "Bookmark").is_some(), "Search");
        // left: Edit; a letter does nothing in the text
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        rest(&mut ui);
        assert!(place(&ui, "Bookmark").is_none());
        assert!(place(&ui, "Select All").is_some(), "Edit");
        // Escape: the menu, then the bar
        ui.key(Modifiers::NONE, Key::Escape);
        rest(&mut ui);
        assert!(place(&ui, "Select All").is_none(), "closed");
        assert!(!in_editor(&mut ui), "on the bar still");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(in_editor(&mut ui));

        // left from the first goes to the last and back
        alt(&mut ui, None);
        let first = focused(&ui);
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        assert_ne!(focused(&ui), first);
        ui.key(Modifiers::NONE, Key::ArrowRight);
        assert_eq!(focused(&ui), first);

        // a letter opens its menu, Enter runs the first entry
        ui.type_text("e");
        rest(&mut ui);
        assert!(place(&ui, "Select All").is_some(), "E");
        assert_eq!(ui.text(), text);
        ui.key(Modifiers::NONE, Key::Escape);
        ui.key(Modifiers::NONE, Key::Escape);
        ui.type_text("x");
        assert_ne!(ui.text(), text);
        let changed = ui.text();
        alt(&mut ui, None);
        ui.type_text("e");
        rest(&mut ui);
        ui.key(Modifiers::NONE, Key::Enter);
        rest(&mut ui);
        assert_eq!(ui.text(), text, "Undo ({changed:.20})");
        assert!(place(&ui, "Select All").is_none(), "still open");
        assert!(in_editor(&mut ui), "after a command");

        // hidden: it shows, and goes again
        set(&mut ui, prefs::GENERAL, "IDC_CHECK_HIDEMENUBAR", true);
        assert!(place(&ui, "File").is_none());
        alt(&mut ui, None);
        assert!(place(&ui, "File").is_some());
        assert!(!in_editor(&mut ui));
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(place(&ui, "File").is_none());
        assert!(in_editor(&mut ui));
    });
}

fn in_bar(ui: &mut Ui) -> bool {
    let id = focused(ui);
    ui.app().menu_bar_state.has_button(id)
}

/// Alt goes on working after what is typed with Shift and AltGr, and in a
/// document that is no text.
#[test]
fn alt_goes_on_working() {
    super::isolated("menu_bar::alt_goes_on_working", || {
        let mut wrong = super::Problems::default();
        let mut ui = open();
        set(&mut ui, prefs::GENERAL, prefs::ALT_FOCUSES_MENU, true);
        let mut held = eframe::HeldKeys::default();
        let mut key = |ui: &mut Ui, key, pressed, modifiers| {
            let mut events = vec![Event::Key {
                key,
                physical_key: Some(Key::Slash),
                pressed,
                repeat: false,
                modifiers,
            }];
            held.settle(Key::Slash, pressed, &mut events);
            for e in events {
                ui.h.event(e);
            }
            ui.frame();
        };
        // Shift is let go before the key, once while it repeats
        for repeats in [false, true] {
            key(&mut ui, Key::Questionmark, true, Modifiers::SHIFT);
            if repeats {
                key(&mut ui, Key::Slash, true, Modifiers::NONE);
            }
            key(&mut ui, Key::Slash, false, Modifiers::NONE);
            let down = ui.h.ctx.input(|i| i.keys_down.clone());
            wrong.check(down.is_empty(), || format!("held: {down:?}"));
            alt(&mut ui, None);
            wrong.check(!in_editor(&mut ui), || format!("after ?, {repeats}"));
            ui.key(Modifiers::NONE, Key::Escape);
        }

        // pressed and released within one frame
        let tap = |ui: &mut Ui, modifiers: Modifiers| {
            ui.h.event(Event::ModifiersChanged(modifiers));
            for pressed in [true, false] {
                ui.h.event(Event::Key {
                    key: Key::AltLeft,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                });
            }
            ui.h.event(Event::ModifiersChanged(Modifiers::NONE));
            ui.settle();
        };
        tap(&mut ui, Modifiers::ALT);
        wrong.check(!in_editor(&mut ui), || "in one frame".into());
        ui.key(Modifiers::NONE, Key::Escape);
        tap(&mut ui, Modifiers::ALT | Modifiers::CTRL);
        wrong.check(in_editor(&mut ui), || "AltGr in one frame".into());

        // a diagram, and the text after it
        let path = super::work_dir().join("flow.drawio");
        let source = include_str!("../../../nex-diagram/tests/sample.drawio");
        std::fs::write(&path, source).unwrap();
        ui.app().open_path(&path);
        rest(&mut ui);
        ui.click_at(pos2(550.0, 400.0));
        for turn in 0..3 {
            alt(&mut ui, None);
            let on = in_bar(&mut ui);
            wrong.check(on, || format!("diagram, {turn}"));
            ui.type_text("e");
            rest(&mut ui);
            let menu = place(&ui, "Select All").is_some();
            wrong.check(menu, || format!("Edit over the diagram, {turn}"));
            ui.key(Modifiers::NONE, Key::Escape);
            ui.key(Modifiers::NONE, Key::Escape);
        }
        ui.app().active = 0;
        rest(&mut ui);
        alt(&mut ui, None);
        let on = in_bar(&mut ui);
        wrong.check(on, || "text after the diagram".into());
        wrong.finish();
    });
}

/// The arrow keys in the sub-menus.
#[test]
fn sub_menus_by_keys() {
    super::isolated("menu_bar::sub_menus_by_keys", || {
        let mut ui = open();
        set(&mut ui, prefs::GENERAL, prefs::ALT_FOCUSES_MENU, true);
        alt(&mut ui, None);
        ui.type_text("e");
        rest(&mut ui);
        let mut found = false;
        for _ in 0..40 {
            if place(&ui, "Increase Line Indent").is_some() {
                found = true;
                break;
            }
            ui.key(Modifiers::NONE, Key::ArrowDown);
        }
        assert!(found, "no sub-menu opened");
        ui.key(Modifiers::NONE, Key::ArrowRight);
        rest(&mut ui);
        ui.shot("sub-menu");
        assert!(place(&ui, "Increase Line Indent").is_some(), "in it");
        // left: back in Edit, not in File
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        rest(&mut ui);
        assert!(place(&ui, "Select All").is_some(), "Edit is open");
        // left again: File
        ui.key(Modifiers::NONE, Key::ArrowLeft);
        rest(&mut ui);
        assert!(place(&ui, "Select All").is_none(), "Edit is still open");
        assert!(place(&ui, "Open Containing Folder").is_some(), "File");
    });
}

#[test]
fn the_editor_gets_the_keyboard_back() {
    super::isolated("menu_bar::the_editor_gets_the_keyboard_back", || {
        let mut ui = open();
        // the status bar takes no keys
        let nothing = pos2(700.0, 690.0);
        assert!(in_editor(&mut ui));
        ui.click_at(nothing);
        rest(&mut ui);
        assert!(in_editor(&mut ui), "on by default");
        set(&mut ui, prefs::GENERAL, prefs::REFOCUS, false);
        ui.click_at(nothing);
        rest(&mut ui);
        assert_eq!(focused(&ui), None, "off");
        set(&mut ui, prefs::GENERAL, prefs::REFOCUS, true);
        rest(&mut ui);
        assert!(in_editor(&mut ui), "on again");

        // a field keeps it
        ui.app().palette.show("");
        rest(&mut ui);
        assert!(!in_editor(&mut ui), "taken from the palette");
        ui.key(Modifiers::NONE, Key::Escape);
        // and so does a dialog
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_SEARCH_FIND);
        rest(&mut ui);
        assert!(!in_editor(&mut ui), "taken from Find");
        ui.key(Modifiers::NONE, Key::Escape);
        rest(&mut ui);
        assert!(in_editor(&mut ui), "Find closed");
        // a message box has it too
        ui.app()
            .run_command(&ctx, crate::master_password::CMD_MASTER_PASSWORD);
        rest(&mut ui);
        ui.type_text("words");
        // (on its text, which takes no keys)
        ui.click_at(pos2(550.0, 340.0));
        rest(&mut ui);
        assert!(!in_editor(&mut ui), "taken from a message box");
        assert!(!ui.text().contains("words"));
    });
}

/// A dialog that opens in the frame in which the editor would get the
/// keyboard back has it, whichever frame that is.
#[test]
fn a_dialog_that_opens_meanwhile_has_the_keyboard() {
    super::isolated(
        "menu_bar::a_dialog_that_opens_meanwhile_has_the_keyboard",
        || {
            let mut wrong = super::Problems::default();
            let mut ui = open();
            let ctx = ui.h.ctx.clone();
            for frames in 0..6 {
                rest(&mut ui);
                let editor = focused(&ui).expect("the editor");
                ctx.memory_mut(|m| m.surrender_focus(editor));
                for _ in 0..frames {
                    ui.frame();
                }
                ui.app()
                    .run_command(&ctx, crate::master_password::CMD_MASTER_PASSWORD);
                rest(&mut ui);
                let has = focused(&ui).is_some() && !in_editor(&mut ui);
                wrong.check(has, || format!("not when it opens after {frames} frames"));
                ui.key(Modifiers::NONE, Key::Escape);
            }
            wrong.finish();
        },
    );
}

#[test]
fn the_palette_as_an_icon() {
    super::isolated("menu_bar::the_palette_as_an_icon", || {
        let mut ui = open();
        let label = "Search documents and commands";
        let field = place(&ui, label).expect("the box");
        assert!(field.width() > 200.0);
        set(&mut ui, prefs::TITLE_BAR, prefs::PALETTE_ICON, true);
        ui.shot("palette-icon");
        let icon = place(&ui, label).expect("the icon");
        assert!(icon.width() < 60.0 && icon.right() < 1100.0 - 130.0);
        ui.click_at(icon.center());
        assert!(ui.app().palette.open);
        ui.shot("palette-icon-open");
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(!ui.app().palette.open);
        ui.key(Modifiers::CTRL | Modifiers::SHIFT, Key::P);
        assert!(ui.app().palette.open);
        ui.key(Modifiers::NONE, Key::Escape);
        set(&mut ui, prefs::TITLE_BAR, prefs::DISABLE_PALETTE, true);
        assert!(place(&ui, label).is_none());
    });
}

/// The pages with the new options.
#[test]
fn the_pages() {
    super::isolated("menu_bar::the_pages", || {
        let mut ui = open();
        for page in [prefs::GENERAL, prefs::TITLE_BAR] {
            let at = crate::dialogs::preference_settings()
                .into_iter()
                .find(|(at, _, _)| {
                    let shown = ui.app().dialogs.preference_page(page);
                    std::ptr::eq(shown, &ui.app().dialogs.preference_pages()[*at])
                });
            let at = at.expect("the page").0;
            ui.app().dialogs.open_preference(at, None, 0.0);
            rest(&mut ui);
            ui.shot(&format!("page-{page}"));
        }
        assert!(place(&ui, "Move to an icon in the title bar").is_some());
    });
}

/// Each entry of each menu has a letter while there are any left, and it
/// chooses the entry.
#[test]
fn letters_in_the_menus() {
    super::isolated("menu_bar::letters_in_the_menus", || {
        let mut wrong = super::Problems::default();
        let mut ui = open();
        set(&mut ui, prefs::GENERAL, prefs::ALT_FOCUSES_MENU, true);
        // (the last one is "▼", the open documents)
        let bar = ui.app().menu_bar_state.bar_letters();
        wrong.check(
            bar.split_last()
                .is_some_and(|(_, menus)| menus.iter().all(Option::is_some)),
            || format!("{bar:?}"),
        );

        // the menus beyond Notepad++
        for (letter, entry) in [("z", "Zed Extensions Manager..."), ("a", "Refresh Models")] {
            alt(&mut ui, None);
            ui.shot("letters-bar");
            ui.type_text(letter);
            rest(&mut ui);
            wrong.check(place(&ui, entry).is_some(), || format!("{letter}: {entry}"));
            alt(&mut ui, None);
            rest(&mut ui);
            wrong.check(in_editor(&mut ui), || format!("after {letter}"));
        }

        // Edit, Select All: A
        alt(&mut ui, None);
        ui.type_text("e");
        rest(&mut ui);
        ui.shot("letters");
        let menus = ui.app().menu_bar_state.letters();
        wrong.check(menus.len() == 1, || format!("{} menus", menus.len()));
        for (label, letter) in &menus[0] {
            println!("{letter:?} {label}");
        }
        let none = menus[0].iter().filter(|(_, l)| l.is_none()).count();
        let had = menus[0].len() - none;
        wrong.check(none < 3 && had > 15, || format!("{none} without a letter"));
        // (Begin/End Select has the same, as in Notepad++: it is not chosen
        // before Enter)
        ui.type_text("s");
        rest(&mut ui);
        wrong.check(place(&ui, "Select All").is_some(), || "one of two".into());
        ui.key(Modifiers::NONE, Key::Enter);
        rest(&mut ui);
        wrong.check(!ui.app().doc().sel.is_empty(), || "Select All".into());
        wrong.check(in_editor(&mut ui), || "after Select All".into());
        wrong.check(place(&ui, "Select All").is_none(), || "still open".into());

        // a sub-menu, and an entry in it, typed at once
        let text = ui.text();
        alt(&mut ui, None);
        for c in ["e", "v"] {
            ui.h.event(Event::Text(c.into()));
        }
        rest(&mut ui);
        rest(&mut ui);
        let menus = ui.app().menu_bar_state.letters();
        ui.shot("letters-sub-menu");
        wrong.check(menus.len() == 2, || format!("{menus:?}"));
        if let Some(sub) = menus.get(1) {
            println!("{sub:?}");
        }
        wrong.check(place(&ui, "iNVERT cASE").is_some(), || {
            "Convert Case to".into()
        });
        // Esc: only the sub-menu
        ui.key(Modifiers::NONE, Key::Escape);
        rest(&mut ui);
        wrong.check(place(&ui, "iNVERT cASE").is_none(), || "Esc".into());
        wrong.check(place(&ui, "Select All").is_some(), || {
            "Esc closed Edit".into()
        });
        ui.type_text("vu");
        ui.type_text("u");
        rest(&mut ui);
        wrong.check(ui.text() == text.to_uppercase(), || {
            format!("{:.30}", ui.text())
        });

        // Alt+F, whatever the preference; a letter without an entry
        set(&mut ui, prefs::GENERAL, prefs::ALT_FOCUSES_MENU, false);
        let before = ui.text();
        ui.key(Modifiers::ALT, Key::E);
        rest(&mut ui);
        wrong.check(place(&ui, "Select All").is_some(), || "Alt+E".into());
        ui.key(Modifiers::NONE, Key::End);
        rest(&mut ui);
        ui.key(Modifiers::NONE, Key::Home);
        rest(&mut ui);
        ui.key(Modifiers::NONE, Key::Escape);
        ui.key(Modifiers::NONE, Key::Escape);
        rest(&mut ui);
        wrong.check(in_editor(&mut ui), || "Esc twice".into());

        // F10 as well
        ui.key(Modifiers::NONE, Key::F10);
        rest(&mut ui);
        wrong.check(in_bar(&mut ui), || "F10".into());
        ui.key(Modifiers::NONE, Key::F10);
        rest(&mut ui);
        wrong.check(in_editor(&mut ui), || "F10 again".into());

        // opened with the mouse
        let edit = place(&ui, "Edit").expect("Edit");
        ui.click_at(edit.center());
        ui.key(Modifiers::NONE, Key::ArrowDown);
        ui.type_text("s");
        ui.key(Modifiers::NONE, Key::Enter);
        rest(&mut ui);
        wrong.check(place(&ui, "Select All").is_none(), || {
            "with the mouse".into()
        });
        wrong.check(ui.text() == before, || "typed into the text".into());
        wrong.finish();
    });
}

/// The same in each mode without bars, some time later as well.
#[test]
fn typing_after_each_bare_mode() {
    super::isolated("menu_bar::typing_after_each_bare_mode", || {
        let mut lost = Vec::new();
        for mode in ["Distraction Free Mode", "Post-It", "Zen Mode"] {
            let mut ui = open();
            ui.key(Modifiers::CTRL, Key::Home);
            let at = place(&ui, "View").expect("View").center();
            ui.click_at(at);
            let all = ui.seen();
            let item = all.iter().find(|s| s.label.starts_with(mode));
            ui.click_at(item.expect(mode).rect.center());
            rest(&mut ui);
            ui.type_text("typed ");
            if !ui.app().doc().text().starts_with("typed ") {
                lost.push(mode);
            }
        }
        assert!(lost.is_empty(), "typed text is lost after {lost:?}");
    });
}
