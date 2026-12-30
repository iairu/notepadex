//! Settings > Edit Popup ContextMenu: contextMenu.xml (and tabContextMenu.xml)
//! edited and saved in the program, and the menus it then has. Nothing is
//! done for a menu that is not open.

use super::driver::{Seen, Ui};
use super::menus::{buttons, new_buttons};
use super::{isolated, work_dir, Problems};
use crate::context_menu::{user_file, BUILT};
use crate::macros::Step;
use crate::resources::cmd::*;
use egui::{pos2, vec2, Key, Modifiers, PointerButton, Pos2};
use std::sync::atomic::Ordering;

const TEXT: Pos2 = pos2(400.0, 300.0);

const EDITED: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus>
    <ScintillaContextMenu>
        <Item MenuEntryName="Edit" MenuItemName="UPPERCASE" ItemNameAs="Shout"/>
        <Item id="0"/>
        <Item MenuEntryName="Macro" MenuItemName="Say hello"/>
        <Item MenuEntryName="Run" MenuItemName="My tool"/>
        <Item MenuEntryName="Git" MenuItemName="Next Change"/>
        <Item MenuEntryName="View" MenuItemName="Word wrap"/>
        <Item FolderName="Codes" PluginEntryName="MIME Tools" PluginCommandItemName="Base64 Encode"/>
        <Item FolderName="Codes" PluginEntryName="MIME Tools" PluginCommandItemName="Base64 Decode" ItemNameAs="Back again"/>
    </ScintillaContextMenu>
</NotepadPlus>
"#;

fn open() -> Ui {
    let file = work_dir().join("words.txt");
    std::fs::write(&file, "some words\n").unwrap();
    Ui::sized(false, &[file], vec2(1200.0, 1000.0))
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

/// The entries of the menu that a right click at `at` opens.
fn menu_at(ui: &mut Ui, at: Pos2) -> Vec<Seen> {
    let before = buttons(ui);
    ui.press_at(at, PointerButton::Secondary);
    new_buttons(ui, &before)
}

fn close(ui: &mut Ui) {
    ui.key(Modifiers::NONE, Key::Escape);
    ui.settle();
}

fn labels(seen: &[Seen]) -> Vec<&str> {
    seen.iter().map(|s| s.label.as_str()).collect()
}

/// `text` in the document that is shown, saved.
fn save(ui: &mut Ui, text: &str) {
    let doc = ui.app().doc();
    let end = doc.len_chars();
    doc.replace_range(0, end, text);
    run(ui, IDM_FILE_SAVE);
}

fn problem(ui: &mut Ui) -> String {
    let m = ui.app().status_message.as_ref();
    m.map(|m| m.0.clone()).unwrap_or_default()
}

#[test]
fn edited_and_saved() {
    isolated("context_menu::edited_and_saved", || {
        let mut wrong = Problems::default();
        let mut ui = open();
        ui.app()
            .macros
            .saved
            .push(("Say hello".into(), vec![Step::Text("hello".into())]));
        ui.app()
            .user_commands
            .push(("My tool".into(), "tool".into()));

        let seen = menu_at(&mut ui, TEXT);
        for name in ["Cut", "Style one token", "Plugin commands", "Hide Lines"] {
            let there = seen.iter().any(|s| s.label.contains(name));
            wrong.check(there, || format!("default: no {name}: {:?}", labels(&seen)));
        }
        ui.shot("context-menu-default");
        close(&mut ui);

        run(&mut ui, IDM_SETTING_EDITCONTEXTMENU);
        let said: String = ui
            .seen()
            .into_iter()
            .map(|s| s.label + s.value.as_str())
            .collect();
        let told = said.contains("as soon as you save") && !said.contains("restart");
        wrong.check(told, || "the message is not shown".into());
        match buttons(&ui).iter().find(|b| b.label == "OK") {
            Some(ok) => ui.click_at(ok.rect.center()),
            None => wrong.add("the message has no OK"),
        }
        ui.settle();
        let shown = ui.app().doc().path.clone();
        wrong.check(
            shown.as_deref().and_then(|p| p.file_name()) == user_file().file_name(),
            || format!("{shown:?} is shown"),
        );
        let text = ui.text();
        wrong.check(text.contains("ItemNameAs"), || {
            format!("the file is not the default: {text}")
        });

        save(&mut ui, EDITED);
        wrong.check(problem(&mut ui).is_empty(), || problem(&mut ui));
        run(&mut ui, IDM_VIEW_WRAP);
        ui.app().activate(0);
        ui.settle();
        ui.app().doc().select(0, 4);
        let seen = menu_at(&mut ui, TEXT);
        let got = labels(&seen);
        let want = [
            "Shout",
            "Say hello",
            "My tool",
            "Next Change",
            "✔ Word wrap",
        ];
        wrong.check(got.len() == 6 && got[..5] == want, || format!("{got:?}"));
        wrong.check(got.last().is_some_and(|l| l.starts_with("Codes")), || {
            format!("no sub-menu: {got:?}")
        });
        // the sub-menu, and what an entry does
        if let Some(folder) = seen.last() {
            let before = buttons(&ui);
            ui.hover(folder.rect.center());
            ui.settle();
            let sub = new_buttons(&ui, &before);
            wrong.check(labels(&sub) == ["Base64 Encode", "Back again"], || {
                format!("in Codes: {:?}", labels(&sub))
            });
            ui.shot("context-menu-edited");
        }
        close(&mut ui);
        close(&mut ui);
        for (name, after) in [("Shout", "SOME words\n"), ("Say hello", "hello words\n")] {
            ui.app().doc().select(0, 4);
            ui.settle();
            // (inside the selection, which a right click elsewhere would end)
            let caret = {
                let active = ui.app().active;
                ui.app().tabs[active].view.caret_rect.expect("in sight")
            };
            let seen = menu_at(&mut ui, caret.center() - vec2(4.0, 0.0));
            match seen.iter().find(|s| s.label == name) {
                Some(entry) => ui.click_at(entry.rect.center()),
                None => wrong.add(format!("no {name} at the selection: {:?}", labels(&seen))),
            }
            ui.settle();
            let text = ui.text();
            wrong.check(text == after, || format!("after {name}: {text:?}"));
        }

        // what is wrong is told, and a broken file changes nothing
        ui.app().activate(1);
        ui.settle();
        save(&mut ui, &EDITED.replace("Next Change", "No Such Thing"));
        let told = problem(&mut ui);
        wrong.check(told.contains("Git > No Such Thing"), || {
            format!("told: {told}")
        });
        save(&mut ui, &EDITED.replace("Word wrap\"/>", "Word wrap\">"));
        let told = problem(&mut ui);
        wrong.check(told.contains("not changed"), || format!("told: {told}"));
        let seen = menu_at(&mut ui, TEXT);
        wrong.check(labels(&seen).contains(&"Shout"), || {
            format!("after a broken file: {:?}", labels(&seen))
        });
        close(&mut ui);
        save(&mut ui, EDITED);
        wrong.check(problem(&mut ui).is_empty(), || problem(&mut ui));
        wrong.finish();
    });
}

#[test]
fn read_at_the_launch() {
    isolated("context_menu::read_at_the_launch", || {
        let mut wrong = Problems::default();
        let file = user_file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            "\u{feff}<NotepadPlus><ScintillaContextMenu>\
             <Item FolderName=\"Clear style\" TranslateID=\"contextMenu-clearStyle\" id=\"43032\"/>\
             <Item MenuEntryName=\"Edit\" MenuItemName=\"Copy\"/>\
             </ScintillaContextMenu></NotepadPlus>",
        )
        .unwrap();
        std::fs::write(
            file.with_file_name("tabContextMenu.xml"),
            "<NotepadPlus><TabContextMenu>\
             <Item MenuEntryName=\"File\" MenuItemName=\"Save As...\" ItemNameAs=\"Save it\"/>\
             <Item MenuEntryName=\"File\" MenuItemName=\"Close\"/>\
             </TabContextMenu></NotepadPlus>",
        )
        .unwrap();
        let mut ui = open();
        crate::native_lang::set(Some("french.xml"));
        ui.settle();
        let seen = menu_at(&mut ui, TEXT);
        let got = labels(&seen);
        wrong.check(
            got.len() == 2 && got[0].starts_with("Dégager le style") && got[1] == "Copier",
            || format!("in French: {got:?}"),
        );
        close(&mut ui);
        crate::native_lang::set(None);
        ui.settle();
        let tab = ui
            .seen()
            .into_iter()
            .find(|s| s.label.contains("words.txt") && s.rect.top() > 30.0)
            .expect("the tab");
        let seen = menu_at(&mut ui, tab.rect.left_center() + vec2(20.0, 0.0));
        wrong.check(labels(&seen) == ["Save it", "Close"], || {
            format!("of the tab: {:?}", labels(&seen))
        });
        wrong.finish();
    });
}

#[test]
fn only_built_when_it_opens() {
    isolated("context_menu::only_built_when_it_opens", || {
        let mut ui = open();
        ui.click_at(TEXT);
        let built = BUILT.load(Ordering::Relaxed);
        for _ in 0..10 {
            ui.type_text(";");
            ui.key(Modifiers::NONE, Key::ArrowLeft);
        }
        ui.wheel(-40.0);
        ui.click_at(TEXT);
        ui.hover(TEXT + vec2(40.0, 10.0));
        assert_eq!(BUILT.load(Ordering::Relaxed), built, "without a menu");
        menu_at(&mut ui, TEXT);
        assert!(BUILT.load(Ordering::Relaxed) > built);
    });
}
