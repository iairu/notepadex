//! The keyboard of a Mac: Cmd does what Ctrl does elsewhere.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use crate::shortcuts::{self, mac, EDIT_KEY};
use egui::{vec2, Event, Key, KeyboardShortcut, Modifiers};

/// The keys as egui reports them on a Mac.
const CMD: Modifiers = Modifiers {
    mac_cmd: true,
    ..Modifiers::COMMAND
};
const CONTROL: Modifiers = Modifiers::CTRL;

#[test]
fn cmd_does_what_ctrl_does() {
    isolated("mac_keys::cmd_does_what_ctrl_does", || {
        mac::set(true);
        let mut wrong = Problems::default();
        let path = work_dir().join("saved.txt");
        std::fs::write(&path, "text").unwrap();
        let mut ui = Ui::sized(false, &[path.clone()], vec2(1000.0, 700.0));
        let on_disk = || std::fs::read_to_string(&path).unwrap();

        for (keys, typed) in [(CMD, "one "), (CONTROL, "two ")] {
            ui.type_text(typed);
            ui.key(keys, Key::S);
            wrong.check(on_disk().contains(typed), || {
                format!("{keys:?}+S did not save {typed:?}")
            });
        }
        ui.key(CMD, Key::Z);
        wrong.check(!ui.text().contains("two "), || "Cmd+Z".into());
        ui.key(CMD | Modifiers::SHIFT, Key::P);
        wrong.check(ui.app().palette.open, || "Cmd+Shift+P".into());
        ui.shot("mac-palette");
        ui.key(Modifiers::NONE, Key::Escape);

        let tabs = ui.app().tabs.len();
        ui.key(CMD, Key::N);
        wrong.check(ui.app().tabs.len() == tabs + 1, || "Cmd+N".into());
        ui.key(CMD, Key::W);
        wrong.check(ui.app().tabs.len() == tabs, || "Cmd+W".into());

        // macOS hides the program with Cmd+H: Replace stays on Control
        ui.key(CMD, Key::H);
        wrong.check(ui.dialogs().is_empty(), || "Cmd+H".into());
        ui.key(CONTROL, Key::H);
        wrong.check(!ui.dialogs().is_empty(), || "Control+H".into());
        wrong.finish();
    });
}

#[test]
fn cmd_is_shown() {
    isolated("mac_keys::cmd_is_shown", || {
        mac::set(true);
        let mut wrong = Problems::default();
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let id = |name| crate::resources::command_id(name).unwrap();
        for (command, keys) in [
            ("IDM_FILE_SAVE", "Cmd+S"),
            ("IDM_FILE_SAVEALL", "Cmd+Shift+S"),
            ("IDM_SEARCH_REPLACE", "Ctrl+H"),
        ] {
            let shown = ui.app().shortcut_text.get(&id(command)).cloned();
            wrong.check(shown.as_deref() == Some(keys), || {
                format!("{command}: {shown:?}, not {keys}")
            });
        }
        let file = ui.seen().into_iter().find(|s| s.label == "File");
        ui.click_at(file.expect("the File menu").rect.center());
        ui.settle();
        ui.shot("mac-file-menu");
        ui.key(Modifiers::NONE, Key::Escape);
        ui.key(Modifiers::NONE, Key::Escape);

        // a shortcut that is pressed with Cmd is kept as Ctrl, and shown as Cmd
        let new = crate::terminal::CMD_TERMINAL_NEW;
        shortcuts::open_command(ui.app(), new);
        ui.settle();
        ui.key(CMD | Modifiers::ALT, Key::F9);
        ui.shot("mac-shortcut-dialog");
        ui.key(Modifiers::NONE, Key::Enter);
        ui.settle();
        wrong.check(ui.app().dialogs.generic_state(EDIT_KEY).is_none(), || {
            "the Shortcut dialog stayed open".into()
        });
        let key = shortcuts::key_of(ui.app(), new);
        let shown = key.map(|k| shortcuts::label(&k));
        wrong.check(shown.as_deref() == Some("Cmd+Alt+F9"), || {
            format!("shown as {shown:?}")
        });
        let written = key.map(|k| shortcuts::written(&k));
        wrong.check(written.as_deref() == Some("Ctrl+Alt+F9"), || {
            format!("written as {written:?}")
        });
        wrong.finish();
    });
}

/// `#`, `@` and `~` are typed with Option and a digit's key, which are no
/// shortcuts then: those of Alt and a digit are Control's.
#[test]
fn symbols_do_not_switch_tabs() {
    isolated("mac_keys::symbols_do_not_switch_tabs", || {
        mac::set(true);
        let mut wrong = Problems::default();
        let files: Vec<_> = (1..=3)
            .map(|n| work_dir().join(format!("{n}.txt")))
            .collect();
        for f in &files {
            std::fs::write(f, "").unwrap();
        }
        let mut ui = Ui::sized(false, &files, vec2(1000.0, 700.0));
        // as a Mac's Slovak keyboard tells them
        let press = |ui: &mut Ui, key, place, m, text: Option<&str>| {
            for pressed in [true, false] {
                ui.h.event(Event::Key {
                    key,
                    physical_key: Some(place),
                    pressed,
                    repeat: false,
                    modifiers: m,
                });
                if let Some(t) = text.filter(|_| pressed) {
                    ui.h.event(Event::Text(t.into()));
                }
            }
            ui.settle();
        };
        for (preset, has_tabs) in [
            (crate::keymap::CMD_KEYMAP_VSCODE, true),
            (crate::keymap::CMD_KEYMAP_SUBLIME, true),
            (crate::keymap::CMD_KEYMAP_ZED, true),
            (crate::keymap::CMD_KEYMAP_JETBRAINS, false),
            (crate::keymap::CMD_KEYMAP_NPP, false),
        ] {
            let ctx = ui.h.ctx.clone();
            ui.app().run_command(&ctx, preset);
            ui.settle();
            ui.app().activate(2);
            ui.app().tab().view.focus = true;
            ui.settle();
            let before = ui.text();
            for (key, text) in [(Key::Num1, "~"), (Key::Num2, "@"), (Key::Num3, "#")] {
                press(&mut ui, key, key, Modifiers::ALT, Some(text));
            }
            let (now, text) = (ui.app().active, ui.text());
            wrong.check(now == 2, || format!("{preset}: a symbol went to tab {now}"));
            wrong.check(
                text.len() == before.len() + 3 && text.contains("~@#"),
                || format!("{preset}: {before:?} became {text:?}"),
            );
            if !has_tabs {
                continue;
            }
            for (key, place, tab) in [
                (Key::Plus, Key::Num1, 0),
                (Key::Num2, Key::Num2, 1),
                (Key::Num3, Key::Num3, 2),
            ] {
                press(&mut ui, key, place, CONTROL, None);
                let now = ui.app().active;
                wrong.check(now == tab, || {
                    format!("{preset}: Control+{place:?} went to tab {now}, not {tab}")
                });
            }
            let id = crate::resources::command_id("IDM_VIEW_TAB1").unwrap();
            let shown = ui.app().shortcut_text.get(&id).cloned();
            wrong.check(shown.as_deref() == Some("Control+1"), || {
                format!("{preset}: shown as {shown:?}")
            });
        }
        wrong.finish();
    });
}

/// The Help Book says the keys of this computer, but for those that are
/// Control's on a Mac too.
#[test]
fn the_help_says_cmd() {
    isolated("mac_keys::the_help_says_cmd", || {
        mac::set(true);
        let mut wrong = Problems::default();
        let mut ui = Ui::sized(false, &[], vec2(1360.0, 860.0));
        ui.app().pending_commands.push(crate::help::CMD_HELP);
        ui.settle();
        let book = ui.app().help.book_now();
        for (page, name, has) in [
            ("customize/keyboard-shortcuts", "mac-help-keys", "Cmd+S"),
            ("getting-started/first-steps", "mac-help-first", "Cmd+C"),
            ("code/terminal", "mac-help-terminal", "Ctrl+C"),
            ("editing/vim-and-helix", "mac-help-vim", "Ctrl+D"),
        ] {
            ui.app().help.window.open(&book, page, None);
            ui.settle();
            ui.shot(name);
            let text = format!("{:?}", book.pages.iter().find(|p| p.key == page));
            wrong.check(text.contains(has), || format!("{page} has no {has}"));
        }
        wrong.finish();
    });
}

/// Control+C stops the program in the terminal; Cmd+C only copies.
#[cfg(unix)]
#[test]
fn control_is_the_shells() {
    isolated("mac_keys::control_is_the_shells", || {
        mac::set(true);
        let mut wrong = Problems::default();
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let ctx = ui.h.ctx.clone();
        // (the terminal shows the keys that `cat` gets as ^N)
        let program = "trap 'echo it stopped' INT; cat; sleep 60";
        let argv = ["/bin/sh", "-c", program];
        crate::terminal::try_shell(ui.app(), &ctx, work_dir(), &argv);
        ui.settle();
        // hidden and shown again, it takes the keyboard
        for _ in 0..2 {
            ui.app().run_command(&ctx, crate::terminal::CMD_TERMINAL);
            ui.settle();
        }
        if !crate::terminal::has_focus(&ui.h.ctx) {
            wrong.add("the terminal has not the keyboard");
        }
        let after = |ui: &mut Ui, text: &str| {
            for _ in 0..40 {
                if crate::terminal::shown_text(ui.app()).contains(text) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
                ui.frame();
            }
            false
        };
        let tabs = ui.app().tabs.len();
        ui.key(CONTROL, Key::N);
        wrong.check(after(&mut ui, "^N"), || "no ^N".into());
        wrong.check(ui.app().tabs.len() == tabs, || "a new document".into());
        ui.h.event(Event::Copy);
        ui.settle();
        ui.type_text("still here");
        wrong.check(after(&mut ui, "still here"), || "typed nothing".into());
        wrong.check(!after(&mut ui, "it stopped"), || "Cmd+C stopped it".into());
        ui.key(CONTROL, Key::C);
        wrong.check(after(&mut ui, "it stopped"), || {
            "Control+C did not stop it".into()
        });
        // the key that hides the terminal is Cmd's, too
        let key = KeyboardShortcut::new(shortcuts::modifiers(true, false, false), Key::J);
        shortcuts::set_key(ui.app(), crate::terminal::CMD_TERMINAL, Some(key));
        ui.key(CONTROL, Key::J);
        wrong.check(ui.app().terminal.open, || "Control+J hid it".into());
        ui.key(CMD, Key::J);
        wrong.check(!ui.app().terminal.open, || "Cmd+J did not hide it".into());
        wrong.finish();
    });
}
