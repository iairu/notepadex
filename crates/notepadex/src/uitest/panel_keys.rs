//! The panels by keyboard: F6 goes round, Ctrl+F6 moves and resizes, and the
//! orange line shows where the keyboard is.

use super::driver::Ui;
use crate::dock::Place;
use crate::panel_keys as keys;
use crate::panels::Panel;
use egui::{pos2, vec2, Id, Key, Modifiers};

const NONE: Modifiers = Modifiers::NONE;

fn open(panels: &[Panel]) -> Ui {
    let dir = super::work_dir();
    let files: Vec<_> = ["one.txt", "two.rs", "three.md"]
        .iter()
        .map(|n| {
            std::fs::write(dir.join(n), "fn first() {}\nfn second() {}\n").unwrap();
            dir.join(n)
        })
        .collect();
    let mut ui = Ui::sized(false, &files, vec2(1200.0, 800.0));
    for p in panels {
        ui.app().panels.show(*p);
    }
    ui.settle();
    ui.click_at(pos2(600.0, 400.0));
    ui
}

fn rest(ui: &mut Ui) {
    for _ in 0..6 {
        ui.frame();
    }
    ui.settle();
}

fn press(ui: &mut Ui, modifiers: Modifiers, key: Key) {
    ui.key(modifiers, key);
    rest(ui);
}

fn has(ui: &mut Ui) -> Option<String> {
    ui.app().panels.dock.focus.key().map(str::to_string)
}

fn in_editor(ui: &mut Ui) -> bool {
    let id = Id::unique(("editor", ui.app().tab().id));
    ui.h.ctx.memory(|m| m.has_focus(id))
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    rest(ui);
}

/// How many points of the picture have the orange of the line.
fn orange(ui: &Ui) -> usize {
    let p = ui.picture();
    let is = |c: &&[u8; 4]| c[..3] == [0xFA, 0xAA, 0x3C];
    p.px.iter().filter(is).count()
}

#[test]
fn f6_goes_round() {
    super::isolated("panel_keys::f6_goes_round", || {
        let mut wrong = super::Problems::default();
        let mut ui = open(&[Panel::DocumentList, Panel::FunctionList]);
        ui.app().find_results.open = true;
        rest(&mut ui);
        wrong.check(has(&mut ui).is_none() && in_editor(&mut ui), || {
            "start".into()
        });
        let tab = orange(&ui);
        wrong.check(tab > 100, || format!("no orange tab: {tab}"));
        let mut seen = Vec::new();
        for _ in 0..4 {
            press(&mut ui, NONE, Key::F6);
            seen.push(has(&mut ui).unwrap_or("text".into()));
            wrong.check(orange(&ui) > 100, || format!("no line: {seen:?}"));
        }
        let mut all = seen.clone();
        all.sort();
        wrong.check(
            all == ["documentlist", "functionlist", "search_results", "text"],
            || format!("{seen:?}"),
        );
        for at in (0..3).rev() {
            press(&mut ui, Modifiers::SHIFT, Key::F6);
            let now = has(&mut ui).unwrap_or("text".into());
            wrong.check(now == seen[at], || format!("back: {now}, not {}", seen[at]));
        }
        // Esc: the text
        while has(&mut ui).as_deref() != Some("documentlist") {
            press(&mut ui, NONE, Key::F6);
        }
        ui.shot("focused");
        press(&mut ui, NONE, Key::Escape);
        wrong.check(in_editor(&mut ui), || "Esc".into());
        // a click shows it as well
        ui.click_at(pos2(80.0, 200.0));
        rest(&mut ui);
        ui.type_text("x");
        wrong.finish();
    });
}

/// The arrow keys and Tab move in the panel, never out of it, and nothing is
/// typed into the text.
#[test]
fn stays_in_the_panel() {
    super::isolated("panel_keys::stays_in_the_panel", || {
        let mut wrong = super::Problems::default();
        let mut ui = open(&[Panel::DocumentList, Panel::FunctionList]);
        let text = ui.text();
        run(&mut ui, keys::CMD_NEXT);
        while has(&mut ui).as_deref() != Some("documentlist") {
            press(&mut ui, NONE, Key::F6);
        }
        // the documents by the arrow keys and Enter
        let before = ui.app().active;
        press(&mut ui, NONE, Key::ArrowUp);
        press(&mut ui, NONE, Key::ArrowUp);
        press(&mut ui, NONE, Key::ArrowUp);
        for _ in 0..2 {
            press(&mut ui, NONE, Key::ArrowDown);
        }
        press(&mut ui, NONE, Key::Enter);
        let after = ui.app().active;
        wrong.check(before != after || after > 0, || format!("{before} {after}"));
        for (m, key) in [
            (NONE, Key::ArrowDown),
            (NONE, Key::ArrowRight),
            (NONE, Key::ArrowLeft),
            (NONE, Key::ArrowUp),
            (NONE, Key::Tab),
            (Modifiers::SHIFT, Key::Tab),
        ] {
            run(&mut ui, keys::CMD_NEXT);
            while has(&mut ui).as_deref() != Some("documentlist") {
                press(&mut ui, NONE, Key::F6);
            }
            for n in 0..12 {
                press(&mut ui, m, key);
                let now = has(&mut ui);
                wrong.check(now.as_deref() == Some("documentlist"), || {
                    format!("{key:?} {m:?}, {n}: {now:?}")
                });
            }
        }
        wrong.check(ui.text() == text, || format!("typed: {:?}", ui.text()));
        wrong.finish();
    });
}

#[test]
fn moves_by_keys() {
    super::isolated("panel_keys::moves_by_keys", || {
        let mut wrong = super::Problems::default();
        let mut ui = open(&[Panel::DocumentList, Panel::FunctionList]);
        while has(&mut ui).as_deref() != Some("documentlist") {
            press(&mut ui, NONE, Key::F6);
        }
        let place = |ui: &mut Ui| ui.app().panels.place(Panel::DocumentList);
        let size = |ui: &mut Ui| ui.app().panels.dock.focus.width("documentlist");
        press(&mut ui, Modifiers::CTRL, Key::F6);
        ui.shot("moving");
        for (key, side) in [
            (Key::ArrowRight, Place::Right),
            (Key::ArrowUp, Place::Top),
            (Key::ArrowDown, Place::Bottom),
            (Key::Space, Place::Float),
            (Key::ArrowLeft, Place::Left),
        ] {
            press(&mut ui, NONE, key);
            let (now, at) = (has(&mut ui), place(&mut ui));
            wrong.check(at == side, || format!("{key:?}: {at:?}"));
            wrong.check(now.as_deref() == Some("documentlist"), || {
                format!("{key:?}: {now:?} has the keyboard")
            });
        }
        // wider, by its own border
        let before = size(&mut ui);
        press(&mut ui, Modifiers::SHIFT, Key::ArrowRight);
        let after = size(&mut ui);
        wrong.check(after > before + 10.0, || format!("{before} to {after}"));
        press(&mut ui, NONE, Key::Enter);
        wrong.check(has(&mut ui).as_deref() == Some("documentlist"), || {
            "after Enter".into()
        });

        // floating: moved and resized
        press(&mut ui, Modifiers::CTRL, Key::F6);
        press(&mut ui, NONE, Key::Space);
        let rect = |ui: &mut Ui| ui.app().panels.dock.float_of("documentlist").unwrap();
        let was = rect(&mut ui);
        press(&mut ui, Modifiers::CTRL, Key::ArrowRight);
        let moved = rect(&mut ui);
        wrong.check(moved.min.x > was.min.x + 10.0, || format!("{was} {moved}"));
        press(&mut ui, Modifiers::SHIFT, Key::ArrowDown);
        let taller = rect(&mut ui);
        wrong.check(
            taller.height() > moved.height() + 10.0 && (taller.width() - moved.width()).abs() < 3.0,
            || format!("{moved} {taller}"),
        );
        ui.shot("floating");
        // Esc: docked at the left again
        press(&mut ui, NONE, Key::Escape);
        let at = place(&mut ui);
        wrong.check(at == Place::Left, || format!("Esc: {at:?}"));
        let now = size(&mut ui);
        wrong.check((now - after).abs() < 2.0, || {
            format!("size: {now}, not {after}")
        });
        wrong.finish();
    });
}

/// Side by side, the tabs of a dock and closing, by the commands.
#[test]
fn commands() {
    super::isolated("panel_keys::commands", || {
        let mut wrong = super::Problems::default();
        let mut ui = open(&[Panel::DocumentList, Panel::Git]);
        press(&mut ui, NONE, Key::F6);
        while has(&mut ui).as_deref() != Some("git") {
            press(&mut ui, NONE, Key::F6);
        }
        press(&mut ui, Modifiers::CTRL | Modifiers::SHIFT, Key::F6);
        let now = has(&mut ui);
        wrong.check(now.as_deref() == Some("documentlist"), || {
            format!("tab: {now:?}")
        });
        run(&mut ui, keys::CMD_SIDE_BY_SIDE);
        let both = [Panel::Git, Panel::DocumentList].map(|p| ui.app().panels.visible(p));
        wrong.check(both == [true, true], || format!("side by side: {both:?}"));
        ui.shot("side-by-side");
        run(&mut ui, keys::CMD_CLOSE);
        let open = ui.app().panels.is_open(Panel::DocumentList);
        wrong.check(!open, || "still open".into());
        wrong.check(in_editor(&mut ui), || "closed: not in the text".into());
        // the terminal gets every key but these
        run(&mut ui, crate::terminal::CMD_TERMINAL);
        let ctx = ui.h.ctx.clone();
        wrong.check(crate::terminal::has_focus(&ctx), || "no terminal".into());
        let now = has(&mut ui);
        wrong.check(now.as_deref() == Some("terminal"), || format!("{now:?}"));
        press(&mut ui, NONE, Key::F6);
        wrong.check(!crate::terminal::has_focus(&ctx), || {
            "F6 in the terminal".into()
        });
        wrong.finish();
    });
}

/// A command as the user picks it, from a menu or the toolbar.
fn pick(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    rest(ui);
    rest(ui);
}

/// What the user opens has the keyboard, and the text has it again when it
/// is closed.
#[test]
fn an_opened_panel_has_the_keyboard() {
    super::isolated("panel_keys::an_opened_panel_has_the_keyboard", || {
        use crate::debugger as debug;
        let mut wrong = super::Problems::default();
        let mut ui = open(&[]);
        let text = ui.text();
        pick(&mut ui, crate::keymap::CMD_KEYMAP_VSCODE);
        // the Explorer by its key, empty and with a folder, whatever had the
        // keyboard in it before
        for folder in [false, true, true] {
            if folder {
                let dir = super::work_dir();
                ui.app().panels.folders = vec![dir];
            }
            press(&mut ui, Modifiers::CTRL, Key::B);
            let now = has(&mut ui);
            wrong.check(now.as_deref() == Some("folderasworkspace"), || {
                format!("Ctrl+B, {folder}: {now:?}")
            });
            let tree = ui.h.ctx.memory(|m| m.has_focus(crate::explorer::tree_id()));
            wrong.check(!folder || tree, || "not in the tree".into());
            ui.shot(&format!("explorer-{folder}"));
            press(&mut ui, NONE, Key::ArrowDown);
            press(&mut ui, Modifiers::CTRL, Key::B);
            wrong.check(has(&mut ui).is_none() && in_editor(&mut ui), || {
                format!("closed, {folder}")
            });
        }
        // the shared project is only there with others
        let own = Panel::OWN.into_iter();
        for p in own.filter(|p| *p != Panel::SharedProject) {
            pick(&mut ui, p.command());
            // (the agent's own dock)
            let key = if p == Panel::Agent && !ui.app().panels.is_open(p) {
                "agent_panel".to_string()
            } else {
                p.key()
            };
            let now = has(&mut ui);
            wrong.check(now.as_ref() == Some(&key), || format!("{p:?}: {now:?}"));
            if ui.app().panels.is_open(p) {
                ui.app().panels.close(p);
            } else {
                pick(&mut ui, p.command());
            }
            rest(&mut ui);
            wrong.check(in_editor(&mut ui), || format!("{p:?} closed"));
        }
        for (key, id) in [
            ("debugger", debug::CMD_DEBUGGER),
            ("debug_watch", debug::CMD_WATCH),
            ("debug_memory", debug::CMD_MEMORY),
            ("debug_code", debug::CMD_DISASSEMBLY),
            ("terminal", crate::terminal::CMD_TERMINAL),
        ] {
            pick(&mut ui, id);
            let now = has(&mut ui);
            wrong.check(now.as_deref() == Some(key), || format!("{key}: {now:?}"));
            let ctx = ui.h.ctx.clone();
            crate::menu_bar::to_document(ui.app(), &ctx);
            rest(&mut ui);
        }
        // the results of a search, open already
        ui.app().find_results.open = true;
        rest(&mut ui);
        wrong.check(in_editor(&mut ui), || "results by themselves".into());
        pick(&mut ui, crate::resources::cmd::IDM_FOCUS_ON_FOUND_RESULTS);
        let now = has(&mut ui);
        wrong.check(now.as_deref() == Some("search_results"), || {
            format!("found results: {now:?}")
        });
        wrong.check(ui.text() == text, || "the text changed".into());
        wrong.finish();
    });
}

/// From the command palette, which gives the keyboard back to the text; and
/// what the user did not open leaves it there.
#[test]
fn only_what_the_user_opens_has_the_keyboard() {
    super::isolated(
        "panel_keys::only_what_the_user_opens_has_the_keyboard",
        || {
            let mut wrong = super::Problems::default();
            let mut ui = open(&[]);
            press(&mut ui, Modifiers::CTRL | Modifiers::SHIFT, Key::P);
            ui.type_text("Document List");
            press(&mut ui, NONE, Key::Enter);
            rest(&mut ui);
            let now = has(&mut ui);
            wrong.check(now.as_deref() == Some("documentlist"), || {
                format!("palette: {now:?}")
            });
            press(&mut ui, NONE, Key::Escape);
            // by itself, over the other
            ui.app().panels.show(Panel::FolderAsWorkspace);
            rest(&mut ui);
            wrong.check(in_editor(&mut ui), || "by itself".into());
            // closed: the one behind it is not opened
            pick(&mut ui, Panel::FolderAsWorkspace.command());
            wrong.check(ui.app().panels.visible(Panel::DocumentList), || {
                "not behind it".into()
            });
            wrong.check(in_editor(&mut ui), || "the one behind".into());
            // brought to the front
            ui.app().panels.show(Panel::FolderAsWorkspace);
            rest(&mut ui);
            pick(&mut ui, Panel::DocumentList.command());
            let now = has(&mut ui);
            wrong.check(now.as_deref() == Some("documentlist"), || {
                format!("to the front: {now:?}")
            });
            // Distraction Free Mode puts them away and brings them back
            press(&mut ui, NONE, Key::Escape);
            for _ in 0..2 {
                pick(&mut ui, crate::resources::cmd::IDM_VIEW_DISTRACTIONFREE);
                wrong.check(in_editor(&mut ui), || "Distraction Free".into());
            }
            wrong.finish();
        },
    );
}

/// A click anywhere in a panel gives it the keyboard, also where nothing is
/// under the pointer, and what the click does is done as well.
#[test]
fn a_click_gives_a_panel_the_keyboard() {
    super::isolated("panel_keys::a_click_gives_a_panel_the_keyboard", || {
        let mut wrong = super::Problems::default();
        let mut ui = open(&[]);
        let text = ui.text();
        let to_text = |ui: &mut Ui| {
            let ctx = ui.h.ctx.clone();
            crate::menu_bar::to_document(ui.app(), &ctx);
            rest(ui);
        };
        let own = Panel::OWN.into_iter();
        for p in own.filter(|p| !matches!(p, Panel::SharedProject | Panel::Agent)) {
            ui.app().panels.show(p);
            rest(&mut ui);
            let key = p.key();
            let Some(r) = ui.app().panels.dock.focus.rect(&key) else {
                wrong.check(false, || format!("{p:?} is not drawn"));
                continue;
            };
            let spots = [
                ("caption", r.min + vec2(20.0, 11.0)),
                ("bottom", pos2(r.center().x, r.bottom() - 12.0)),
            ];
            for (name, at) in spots {
                to_text(&mut ui);
                wrong.check(in_editor(&mut ui), || format!("{p:?}, {name}: before"));
                ui.click_at(at);
                rest(&mut ui);
                let now = has(&mut ui);
                wrong.check(now.as_ref() == Some(&key), || {
                    format!("{p:?}, {name}: {now:?}")
                });
            }
            ui.app().panels.close(p);
            rest(&mut ui);
            wrong.check(in_editor(&mut ui), || format!("{p:?} closed"));
        }

        // typed into nothing, and Esc goes back
        ui.app().panels.show(Panel::Git);
        ui.app().panels.show(Panel::DocumentList);
        rest(&mut ui);
        let list = ui.app().panels.dock.focus.rect("documentlist").unwrap();
        let empty = pos2(list.center().x, list.center().y);
        ui.click_at(empty);
        rest(&mut ui);
        ui.shot("clicked");
        ui.type_text("x");
        press(&mut ui, NONE, Key::Enter);
        press(&mut ui, NONE, Key::Space);
        let now = has(&mut ui);
        wrong.check(now.as_deref() == Some("documentlist"), || {
            format!("typed: {now:?}")
        });
        wrong.check(ui.text() == text, || "typed into the text".into());
        press(&mut ui, NONE, Key::ArrowDown);
        let now = has(&mut ui);
        wrong.check(now.as_deref() == Some("documentlist"), || {
            format!("arrow key: {now:?}")
        });
        press(&mut ui, NONE, Key::Escape);
        wrong.check(in_editor(&mut ui), || "Esc".into());

        // the tab of the panel behind it: that one has the keyboard
        let tab = ui.seen().into_iter().find(|s| s.label == "Git");
        match tab {
            Some(tab) => {
                ui.click_at(tab.rect.center());
                rest(&mut ui);
                let now = has(&mut ui);
                wrong.check(now.as_deref() == Some("git"), || format!("tab: {now:?}"));
            }
            None => wrong.check(false, || "no tab of Git".into()),
        }
        // unpinned with the mouse, it keeps the keyboard
        ui.app().panels.show(Panel::FunctionList);
        rest(&mut ui);
        let at = ui.app().panels.dock.focus.rect("functionlist").unwrap();
        ui.click_at(pos2(at.right() - 30.0, at.top() + 11.0));
        rest(&mut ui);
        match ui.seen().into_iter().find(|s| s.label == "Unpin (Float)") {
            Some(entry) => {
                ui.click_at(entry.rect.center());
                rest(&mut ui);
                let now = has(&mut ui);
                wrong.check(now.as_deref() == Some("functionlist"), || {
                    format!("unpinned: {now:?}")
                });
            }
            None => wrong.check(false, || "no entry to unpin".into()),
        }
        ui.app().panels.close(Panel::FunctionList);
        rest(&mut ui);
        // its menu, closed again
        let git = ui.app().panels.dock.focus.rect("git").unwrap();
        ui.click_at(pos2(git.right() - 30.0, git.top() + 11.0));
        rest(&mut ui);
        ui.click_at(pos2(git.center().x, git.bottom() - 40.0));
        rest(&mut ui);
        let now = has(&mut ui);
        wrong.check(now.as_deref() == Some("git"), || format!("menu: {now:?}"));

        // floating, and back into the text by a click
        ui.app().panels.dock.set_place("git", Place::Float);
        rest(&mut ui);
        to_text(&mut ui);
        let git = ui.app().panels.dock.float_of("git").unwrap();
        ui.click_at(pos2(git.center().x, git.bottom() - 20.0));
        rest(&mut ui);
        let now = has(&mut ui);
        wrong.check(now.as_deref() == Some("git"), || {
            format!("floating: {now:?}")
        });
        let area = ui.app().views.area;
        ui.click_at(pos2(area.right() - 60.0, area.bottom() - 20.0));
        rest(&mut ui);
        wrong.check(in_editor(&mut ui), || "a click on the text".into());

        // a document of the list is opened: the keyboard goes to it
        let before = ui.app().active;
        let other = usize::from(before == 0);
        ui.click_at(pos2(
            list.center().x,
            list.top() + 52.0 + 20.0 * other as f32,
        ));
        rest(&mut ui);
        wrong.check(ui.app().active == other, || "no other document".into());
        let now = has(&mut ui);
        wrong.check(in_editor(&mut ui), || {
            format!("the document opened: {now:?}")
        });
        wrong.finish();
    });
}
