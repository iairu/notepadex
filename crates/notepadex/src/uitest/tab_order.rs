//! Tab goes round every dialog: to each control that can be used, one after
//! the other as they are read, and never to something that cannot be seen.

use super::driver::Ui;
use super::menus::{close_dialogs, entries_of, open_entry, open_entry_sized, plain};
use super::{isolated, Problems};
use egui::accesskit::Role;
use egui::{Id, Key, Modifiers, Rect};
use std::collections::BTreeSet;

const NONE: Modifiers = Modifiers::NONE;

fn near(a: Rect, b: Rect) -> bool {
    a.min.distance(b.min) < 3.0 && a.max.distance(b.max) < 3.0
}

/// What has the keyboard: its place, and what a screen reader says it is.
fn focused(ui: &Ui) -> Option<(Id, Rect, String)> {
    let id = ui.h.ctx.memory(|m| m.focused())?;
    let w =
        ui.h.ctx
            .viewport(|v| v.this_pass.widgets.get(id).copied())?;
    let all = ui.seen();
    let named = all.iter().filter(|s| near(s.rect, w.rect));
    let mut named = named.filter(|s| s.role != Role::Label && s.role != Role::GenericContainer);
    let name = named.next_back().map(|s| {
        let text = if s.label.is_empty() {
            &s.value
        } else {
            &s.label
        };
        let text: String = text.chars().take(40).collect();
        format!("{:?} {text:?}", s.role)
    });
    let r = w.rect;
    let name = name.unwrap_or_else(|| format!("unknown {:?}", w.sense));
    let place = format!(
        "{:.0},{:.0} {:.0}x{:.0}",
        r.left(),
        r.top(),
        r.width(),
        r.height()
    );
    Some((id, w.interact_rect, format!("{name} [{place}]")))
}

fn tab(ui: &mut Ui, m: Modifiers) {
    ui.key(m, Key::Tab);
}

/// Goes round what is open.
fn check(ui: &mut Ui, what: &str, problems: &mut Problems) {
    let mut all: Vec<(Id, String)> = Vec::new();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, ui.size);
    let mut visited = Vec::new();
    let text = ui.text();
    problems.check(
        focused(ui).is_none_or(|f| !f.2.contains("MultilineTextInput \"sample")),
        || format!("{what}: the text still has the keyboard"),
    );
    for n in 0..400 {
        tab(ui, NONE);
        let Some((id, seen, name)) = focused(ui) else {
            let last = all.last().map(|(_, n)| n.clone());
            problems.add(format!("{what}: Tab {n} loses the keyboard after {last:?}"));
            return;
        };
        if all.iter().any(|(i, _)| *i == id) {
            let first = &all[0];
            problems.check(first.0 == id, || {
                format!("{what}: goes round to {name}, not to {}", first.1)
            });
            break;
        }
        let part = seen.intersect(screen).size();
        problems.check(part.min_elem() >= 2.0, || {
            format!("{what}: {name} cannot be seen: {seen:?}")
        });
        problems.check(!name.starts_with("unknown"), || format!("{what}: {name}"));
        visited.push(seen);
        all.push((id, name));
        // what could be reached here was in sight
    }
    problems.check(ui.text() == text, || format!("{what}: a tab was typed"));
    println!("== {what}");
    for (_, n) in &all {
        println!("   {n}");
    }
    let ids: Vec<Id> = ui.h.ctx.viewport(|v| {
        let every = v.this_pass.widgets.layers().flat_map(|(_, l)| l.iter());
        every.map(|w| w.id).collect()
    });
    let mut rows = ids;
    rows.retain(|id| crate::tab_order::is_row(&ui.h.ctx, *id));
    let all_widgets: Vec<Rect> = ui.h.ctx.viewport(|v| {
        let every = v.this_pass.widgets.layers().flat_map(|(_, l)| l.iter());
        every
            .filter(|w| {
                w.enabled
                    && w.sense.is_focusable()
                    && !all.iter().any(|(id, _)| *id == w.id)
                    && !rows.contains(&w.id)
            })
            .map(|w| w.interact_rect)
            .collect()
    });
    let missing: Vec<String> = ui
        .seen()
        .into_iter()
        .filter(|s| s.dialog.is_some() && s.enabled && super::dialogs::control(s.role))
        .filter(|s| screen.contains_rect(s.rect) && s.label != "Close window")
        // (a text that is only to be read, or it is further down)
        .filter(|s| all_widgets.iter().any(|w| near(*w, s.rect)))
        .filter(|s| {
            !visited
                .iter()
                .any(|v| near(*v, s.rect) || v.contains(s.rect.center()))
        })
        .map(|s| format!("{:?} {:?} {:?}", s.role, s.label, s.rect))
        .collect();
    problems.check(missing.is_empty(), || {
        format!("{what}: never reached: {missing:#?}")
    });
    // back the same way
    if all.len() > 1 {
        tab(ui, Modifiers::SHIFT);
        let now = focused(ui);
        let last = all.last().unwrap();
        problems.check(now.as_ref().is_some_and(|n| n.0 == last.0), || {
            format!("{what}: back to {now:?}, not to {}", last.1)
        });
    }
}

fn walk(title: &str) {
    let mut problems = Problems::default();
    let mut seen = BTreeSet::new();
    for e in entries_of(title) {
        let Some(mut ui) = open_entry(&e, false) else {
            continue;
        };
        let names = ui.dialogs();
        // (a pane is no dialog)
        let pane =
            ["Debugger", "Graph", "Synced_sessions"].contains(&names.first().map_or("", |n| n));
        if pane || names.is_empty() || !seen.insert(names.clone()) {
            continue;
        }
        check(
            &mut ui,
            &format!("{} ({})", names.join(", "), plain(&e)),
            &mut problems,
        );
        close_dialogs(&mut ui);
    }
    problems.finish();
}

macro_rules! menus {
    ($($test:ident $title:literal,)*) => {
        $(#[test]
        #[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
        fn $test() {
            isolated(concat!("tab_order::", stringify!($test)), || walk($title));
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
    plugins "Plugins",
    extensions "Zed Extensions",
    agents "Agents",
    window "Window",
    help "?",
}

fn command(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

#[test]
fn common_dialogs() {
    isolated("tab_order::common_dialogs", || {
        use crate::resources::cmd;
        let mut problems = Problems::default();
        for (what, id) in [
            ("Find", cmd::IDM_SEARCH_FIND),
            ("Replace", cmd::IDM_SEARCH_REPLACE),
            ("Go to", cmd::IDM_SEARCH_GOTOLINE),
            ("Shortcut Mapper", cmd::IDM_SETTING_SHORTCUT_MAPPER),
        ] {
            let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 800.0));
            command(&mut ui, id);
            check(&mut ui, what, &mut problems);
            ui.shot(&format!("tab-{what}"));
            close_dialogs(&mut ui);
        }
        problems.finish();
    });
}

/// Every page of Preferences.
#[test]
#[ignore = "takes minutes: cargo test -p notepadex uitest:: -- --include-ignored"]
fn preferences() {
    isolated("tab_order::preferences", || {
        let mut problems = Problems::default();
        let settings = entries_of("Settings");
        let mut entries = settings.iter();
        let entry = entries
            .find(|e| plain(e).ends_with("Preferences..."))
            .unwrap();
        let mut ui = open_entry_sized(entry, false, egui::vec2(1100.0, 800.0)).unwrap();
        let pages = |ui: &Ui| -> Vec<super::driver::Seen> {
            let all = ui.seen().into_iter();
            all.filter(|s| s.dialog.is_some() && s.role == Role::ListItem)
                .collect()
        };
        let list = pages(&ui)[0].rect;
        for name in pages(&ui).into_iter().map(|p| p.label) {
            for turn in [0.0, 2000.0, -2000.0] {
                ui.hover(list.center());
                if turn != 0.0 {
                    ui.wheel(turn);
                }
                let row = pages(&ui).into_iter().find(|s| s.label == name).unwrap();
                ui.click_at(row.rect.center());
                let shown = |s: &super::driver::Seen| {
                    s.label == name && (s.selected || s.toggled == Some(true))
                };
                if pages(&ui).iter().any(shown) {
                    break;
                }
            }
            check(&mut ui, &format!("Preferences > {name}"), &mut problems);
        }
        close_dialogs(&mut ui);
        problems.finish();
    });
}

/// The main window: from the menu bar over the toolbar and the tabs.
#[test]
fn main_window() {
    isolated("tab_order::main_window", || {
        let mut problems = Problems::default();
        let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 800.0));
        let text = ui.text();
        ui.h.ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        let mut all = Vec::new();
        for n in 0..200 {
            tab(&mut ui, NONE);
            let Some((id, seen, name)) = focused(&ui) else {
                problems.add(format!("Tab {n} loses it after {:?}", all.last()));
                break;
            };
            problems.check(seen.size().min_elem() >= 2.0, || {
                format!("not seen: {name}")
            });
            problems.check(!name.starts_with("unknown"), || name.clone());
            println!("   {name}");
            if name.contains("\"Editor\"") {
                break;
            }
            if all.contains(&(id, name.clone())) {
                break;
            }
            all.push((id, name));
        }
        problems.check(ui.text() == text, || "a tab was typed".into());
        problems.finish();
    });
}
