//! File > Workspaces: what is open gets a name, with or without a folder,
//! and comes back with its layout.

use super::driver::{Seen, Ui};
use super::Problems;
use crate::panels::Panel;
use crate::saved_workspaces::{CMD_CLOSE, CMD_RENAME, CMD_SAVE};
use crate::views::{drop_tab, Drop, Side};
use egui::{vec2, Key, Modifiers};
use std::path::{Path, PathBuf};

fn find(ui: &Ui, label: &str) -> Option<Seen> {
    ui.seen().into_iter().find(|s| s.label.trim() == label)
}

/// (in the window that asks for a name, if it is there)
fn click(ui: &mut Ui, label: &str) {
    let mut seen = ui.seen();
    seen.retain(|s| s.label.trim() == label);
    seen.sort_by_key(|s| s.dialog.is_none());
    let at = seen.first().unwrap_or_else(|| panic!("no {label}"));
    ui.click_at(at.rect.center());
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

/// The name is typed over the one that is proposed.
fn name(ui: &mut Ui, command: i32, name: &str) {
    run(ui, command);
    ui.key(Modifiers::COMMAND, Key::A);
    ui.type_text(name);
    ui.key(Modifiers::NONE, Key::Enter);
    ui.settle();
}

/// The commands of the palette do what the menu does.
fn command(ui: &mut Ui, name: &str) -> Option<i32> {
    let list = crate::saved_workspaces::entries(ui.app());
    let is_it = |label: &str| label == format!("File: Open Workspace: {name}");
    list.into_iter().find(|(_, l)| is_it(l)).map(|(id, _)| id)
}

fn open(ui: &mut Ui, name: &str) {
    let id = command(ui, name).unwrap_or_else(|| panic!("no workspace {name}"));
    run(ui, id);
}

fn files(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    let one = |n: &&str| {
        let file = dir.join(format!("{n}.txt"));
        std::fs::write(&file, *n).unwrap();
        file
    };
    names.iter().map(one).collect()
}

/// The names of the tabs in each view, from left to right.
fn views(ui: &mut Ui) -> Vec<Vec<String>> {
    let app = ui.app();
    let names = |v| {
        let tabs = crate::views::tabs_in(app, v);
        tabs.map(|i| app.tabs[i].name()).collect()
    };
    let ids = crate::views::view_ids(app);
    ids.into_iter().map(names).collect()
}

fn split_right(ui: &mut Ui, name: &str) {
    let app = ui.app();
    let id = app.tabs.iter().find(|t| t.name() == name).unwrap().id;
    drop_tab(app, id, Drop::Split(None, Side::Right));
    ui.settle();
}

#[test]
fn a_workspace_without_a_folder_has_its_layout() {
    super::isolated(
        "saved_workspaces::a_workspace_without_a_folder_has_its_layout",
        || {
            let mut p = Problems::default();
            let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
            let start = files(&dir, &["a", "b"]);
            let mut ui = Ui::sized(false, &start, vec2(1200.0, 800.0));
            split_right(&mut ui, "b.txt");
            ui.app().views.layout.set_ratio(&[], 0.7);
            ui.app().panels.show(Panel::DocumentList);
            ui.settle();
            assert!(ui.app().panels.folders.is_empty());
            run(&mut ui, CMD_SAVE);
            ui.shot("save-workspace-no-folder");
            let proposed = ui.seen().into_iter().any(|s| s.value == "Workspace");
            p.check(proposed, || "no name is proposed".into());
            click(&mut ui, "Cancel");
            p.check(command(&mut ui, "Workspace").is_none(), || {
                "Cancel saved it".into()
            });
            name(&mut ui, CMD_SAVE, "Notes");
            p.check(ui.app().saved_workspaces.name() == Some("Notes"), || {
                "it is not open".into()
            });
            p.check(ui.app().panels.is_open(Panel::DocumentList), || {
                "saving it closed a panel".into()
            });

            // another one, with another layout and a file of its own
            name(&mut ui, CMD_SAVE, "Other");
            ui.app().panels.close(Panel::DocumentList);
            ui.app().panels.show(Panel::FunctionList);
            let c = files(&dir, &["c"]).remove(0);
            ui.app().open_path(&c);
            ui.settle();

            open(&mut ui, "Notes");
            let seen = views(&mut ui);
            p.check(seen == [["a.txt"], ["b.txt"]], || {
                format!("Notes: {seen:?}")
            });
            let ratio = match &ui.app().views.layout {
                crate::views::Layout::Split { ratio, .. } => *ratio,
                _ => 0.0,
            };
            p.check((ratio - 0.7).abs() < 0.01, || format!("split at {ratio}"));
            let panels = &ui.app().panels;
            p.check(
                panels.is_open(Panel::DocumentList) && !panels.is_open(Panel::FunctionList),
                || "the panels of Notes did not come back".into(),
            );
            ui.shot("workspace-notes");

            // it was kept up to date without being saved again
            open(&mut ui, "Other");
            let seen = views(&mut ui).concat();
            p.check(seen.iter().any(|n| n == "c.txt"), || {
                format!("Other: {seen:?}")
            });
            let panels = &ui.app().panels;
            p.check(
                !panels.is_open(Panel::DocumentList) && panels.is_open(Panel::FunctionList),
                || "the panels of Other did not come back".into(),
            );

            // closed: what is open stays, and changes are not the workspace's
            let before = views(&mut ui);
            run(&mut ui, CMD_CLOSE);
            p.check(views(&mut ui) == before, || {
                "closing it closed files".into()
            });
            let ids: Vec<u64> = ui.app().tabs.iter().map(|t| t.id).collect();
            ui.app().request_close(ids);
            ui.settle();
            open(&mut ui, "Other");
            let after = views(&mut ui);
            p.check(after == before, || format!("{after:?}, not {before:?}"));
            p.finish();
        },
    );
}

#[test]
fn folders_come_back_and_nothing_unsaved_is_lost() {
    super::isolated(
        "saved_workspaces::folders_come_back_and_nothing_unsaved_is_lost",
        || {
            let mut p = Problems::default();
            let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
            let (one, two) = (dir.join("one"), dir.join("two"));
            std::fs::create_dir_all(&one).unwrap();
            std::fs::create_dir_all(&two).unwrap();
            let a = files(&one, &["a", "gone"]);
            let b = files(&two, &["b"]).remove(0);
            let mut ui = Ui::sized(
                false,
                &[one.clone(), a[0].clone(), a[1].clone()],
                vec2(1200.0, 800.0),
            );
            let folders = ui.app().panels.folders.clone();
            name(&mut ui, CMD_SAVE, "One");
            p.check(find(&ui, "Folders").is_some(), || "no Explorer".into());

            // a recent folder is another project: One stays as it is
            let ctx = ui.h.ctx.clone();
            crate::file_finder::open_recent(ui.app(), &ctx, &two);
            ui.app().palette.close();
            ui.settle();
            p.check(ui.app().saved_workspaces.current().is_none(), || {
                "still in One".into()
            });
            ui.app().open_path(&b);
            ui.app().tab().doc.insert("changed ");
            ui.app().new_document();
            ui.app().tab().doc.insert("never saved");
            ui.settle();
            // its drive is not there today
            let aside = dir.join("aside.txt");
            std::fs::rename(&a[1], &aside).unwrap();
            // (closed, or it would only stay open)
            let ids: Vec<u64> = (ui.app().tabs.iter())
                .filter(|t| t.doc.path.as_ref() == Some(&a[1]))
                .map(|t| t.id)
                .collect();
            ui.app().request_close(ids);
            ui.settle();
            open(&mut ui, "One");
            p.check(ui.app().panels.folders == folders, || {
                format!("{:?}", ui.app().panels.folders)
            });
            let texts: Vec<String> = ui.app().tabs.iter().map(|t| t.doc.text()).collect();
            for text in ["a", "changed b", "never saved"] {
                p.check(texts.iter().any(|t| t == text), || {
                    format!("{text:?} is lost: {texts:?}")
                });
            }
            // two more of its own, stored, and the drive is back
            ui.app().panels.show(Panel::DocumentList);
            ui.settle();
            run(&mut ui, CMD_CLOSE);
            std::fs::rename(&aside, &a[1]).unwrap();
            open(&mut ui, "One");
            let there = |ui: &mut Ui| {
                let mut tabs = ui.app().tabs.iter();
                tabs.any(|t| t.doc.path.as_ref() == Some(&a[1]))
            };
            p.check(there(&mut ui), || {
                "the file that was missing for a while is forgotten".into()
            });
            p.finish();
        },
    );
}

#[test]
fn workspaces_are_renamed_replaced_and_deleted_in_the_menu() {
    super::isolated(
        "saved_workspaces::workspaces_are_renamed_replaced_and_deleted_in_the_menu",
        || {
            let mut p = Problems::default();
            let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
            let mut ui = Ui::sized(false, &files(&dir, &["a"]), vec2(1200.0, 900.0));
            name(&mut ui, CMD_SAVE, "First");
            name(&mut ui, CMD_SAVE, "Second");
            name(&mut ui, CMD_RENAME, "Third");
            let names = |ui: &mut Ui| {
                let list = crate::saved_workspaces::entries(ui.app());
                let name = |l: String| l.rsplit(": ").next().unwrap().to_owned();
                list.into_iter().map(|(_, l)| name(l)).collect::<Vec<_>>()
            };
            let now = names(&mut ui);
            p.check(now == ["First", "Third"], || format!("renamed: {now:?}"));

            // a name that is taken: Enter is not enough
            name(&mut ui, CMD_SAVE, "first");
            p.check(ui.app().saved_workspaces.name() == Some("Third"), || {
                "replaced without a click".into()
            });
            ui.shot("save-workspace-taken");
            click(&mut ui, "Replace");
            ui.settle();
            let now = names(&mut ui);
            p.check(now == ["first", "Third"], || format!("replaced: {now:?}"));

            click(&mut ui, "File");
            click(&mut ui, "Workspaces");
            ui.shot("workspaces-menu");
            for entry in ["Save Workspace...", "Rename Workspace...", "Third"] {
                p.check(find(&ui, entry).is_some(), || format!("no {entry}"));
            }
            click(&mut ui, "Delete Workspace");
            let third = ui.seen().into_iter().filter(|s| s.label == "Third").last();
            ui.click_at(third.unwrap().rect.center());
            ui.settle();
            let now = names(&mut ui);
            p.check(now == ["first"], || format!("deleted: {now:?}"));
            p.finish();
        },
    );
}

/// The window of a session comes back in its workspace.
#[test]
fn the_workspace_is_open_after_a_restart() {
    super::isolated(
        "saved_workspaces::the_workspace_is_open_after_a_restart",
        || {
            let mut p = Problems::default();
            let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
            let start = files(&dir, &["a", "b"]);
            let mut ui = Ui::sized(false, &start, vec2(1200.0, 800.0));
            ui.app().panels.show(Panel::DocumentList);
            ui.settle();
            name(&mut ui, CMD_SAVE, "Notes");
            let session = crate::session::snapshot(ui.app());
            crate::saved_workspaces::on_exit(ui.app());
            drop(ui);

            let mut ui = Ui::sized(false, &[], vec2(1200.0, 800.0));
            p.check(ui.app().saved_workspaces.current().is_none(), || {
                "a new window has it open".into()
            });
            let text = session.to_json();
            let session = nex_session::Session::from_json(&text, "").unwrap();
            crate::session::restore_folders(ui.app(), &session);
            assert!(crate::session::apply(ui.app(), &session));
            ui.settle();
            p.check(ui.app().saved_workspaces.name() == Some("Notes"), || {
                "the workspace is not open".into()
            });
            p.check(ui.app().panels.is_open(Panel::DocumentList), || {
                "without its panels".into()
            });
            // quitting asks about unsaved text and closes that document: the
            // workspace keeps the file
            ui.app().tab().doc.insert("x");
            crate::saved_workspaces::before_exit(ui.app());
            let ids: Vec<u64> = ui.app().tabs.iter().map(|t| t.id).collect();
            for id in ids {
                ui.app().remove_tab(id);
            }
            crate::saved_workspaces::on_exit(ui.app());
            drop(ui);
            let mut ui = Ui::sized(false, &[], vec2(1200.0, 800.0));
            open(&mut ui, "Notes");
            let seen = views(&mut ui).concat();
            p.check(seen == ["a.txt", "b.txt"], || format!("{seen:?}"));
            p.finish();
        },
    );
}
