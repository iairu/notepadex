//! Settings > Customize Toolbar: buttons for any menu command, taken off,
//! moved and named, and the plugins' buttons.

use super::driver::{Seen, Ui};
use super::{isolated, take_ran, Problems};
use crate::npp::ToolbarButton;
use crate::resources::cmd;
use egui::accesskit::Role;
use egui::{vec2, PointerButton};

const SIZE: egui::Vec2 = vec2(1200.0, 800.0);

/// The names of the toolbar's buttons that are shown, in their order.
fn bar(ui: &Ui) -> Vec<Seen> {
    // below the menus, above the tabs
    let y = ui.find("Save All").map_or(76.0, |b| b.rect.center().y);
    ui.seen()
        .into_iter()
        .filter(|s| s.role == Role::Button && s.dialog.is_none())
        .filter(|s| (s.rect.center().y - y).abs() < 4.0)
        .collect()
}

fn names(ui: &Ui) -> Vec<String> {
    bar(ui).into_iter().map(|b| b.label).collect()
}

fn on_bar(ui: &Ui, name: &str) -> Seen {
    let all = bar(ui);
    all.iter()
        .find(|b| b.label == name)
        .unwrap_or_else(|| panic!("no {name} on the toolbar: {:?}", names(ui)))
        .clone()
}

impl Ui {
    fn find(&self, label: &str) -> Option<Seen> {
        self.seen().into_iter().find(|s| s.label == label)
    }

    /// Clicks what has this name in the window of the toolbar.
    fn in_window(&mut self, label: &str) {
        let all = self.seen();
        let s = all
            .iter()
            .find(|s| s.dialog.is_some() && s.label == label)
            .unwrap_or_else(|| panic!("no {label} in the window"));
        self.click_at(s.rect.center());
    }

    fn customize(&mut self) {
        let ctx = self.h.ctx.clone();
        self.app().run_command(&ctx, crate::toolbar::CMD_CUSTOMIZE);
        self.settle();
    }

    fn search(&mut self, text: &str) {
        self.in_window("Search the commands");
        let all = egui::Modifiers::COMMAND | egui::Modifiers::CTRL;
        self.key(all, egui::Key::A);
        self.type_text(text);
    }
}

#[test]
fn any_command_can_be_a_button() {
    isolated("toolbar::any_command_can_be_a_button", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        let first = names(&ui);
        assert_eq!(&first[..3], ["New", "Open", "Save"], "{first:?}");
        ui.shot("toolbar-default");
        ui.app().doc().replace_range(0, 0, "abc");
        ui.app().doc().select(0, 3);

        // from a menu, by its name
        ui.customize();
        ui.search("uppercase");
        ui.shot("toolbar-search");
        ui.in_window("Edit > Convert Case to > UPPERCASE");
        // and a default button off
        ui.search("file close all");
        ui.in_window("File > Close All");
        ui.search("");
        ui.shot("toolbar-window");
        ui.in_window("Close");
        let now = names(&ui);
        assert!(!now.contains(&"Close All".to_string()), "{now:?}");
        assert_eq!(now.last().unwrap(), "UPPERCASE");
        take_ran();
        let at = on_bar(&ui, "UPPERCASE").rect.center();
        ui.click_at(at);
        assert_eq!(take_ran(), [cmd::IDM_EDIT_UPPERCASE]);
        assert_eq!(ui.text(), "ABC");

        // kept, and read again
        let ctx = ui.h.ctx.clone();
        crate::config::Config::autosave(ui.app(), &ctx, true);
        let stored = crate::config::read();
        let value = &stored["GUIConfig/NotepadEXToolbar/buttons"];
        assert!(value.ends_with(&format!("|{}", cmd::IDM_EDIT_UPPERCASE)));
        let again = Ui::sized(false, &[], SIZE);
        assert_eq!(names(&again), now);

        // back to Notepad++'s, and that undone
        ui.customize();
        ui.in_window("Reset to Default");
        assert_eq!(names(&ui), first);
        ui.in_window("Undo Reset");
        assert_eq!(names(&ui), now);
    });
}

#[test]
fn buttons_move_and_have_texts() {
    isolated("toolbar::buttons_move_and_have_texts", || {
        let mut ui = Ui::sized(true, &[], SIZE);
        ui.customize();
        // the second button up, by the buttons and by dragging
        ui.in_window("Open");
        ui.in_window("Move Up");
        assert_eq!(&names(&ui)[..2], ["Open", "New"]);
        let row = |ui: &Ui, name: &str| {
            let all = ui.seen();
            all.into_iter()
                .find(|s| s.dialog.is_some() && s.label == name)
                .unwrap()
                .rect
        };
        let from = row(&ui, "Open").center();
        let to = row(&ui, "Save").center() + vec2(0.0, 6.0);
        ui.hover(from);
        let press = |ui: &mut Ui, pos, pressed| {
            ui.h.event(egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            ui.settle();
        };
        press(&mut ui, from, true);
        ui.hover(from + vec2(0.0, 12.0));
        ui.hover(to);
        ui.shot("toolbar-drag");
        press(&mut ui, to, false);
        assert_eq!(&names(&ui)[..3], ["New", "Save", "Open"]);

        // a text beside the icon
        let narrow = on_bar(&ui, "Open").rect.width();
        ui.in_window("Text on the button");
        ui.type_text("Open");
        assert!(on_bar(&ui, "Open").rect.width() > narrow + 15.0);
        ui.in_window("Add Separator");
        ui.shot("toolbar-text");
        ui.in_window("Close");

        // the toolbar's own menu, on a greyed out button too
        for name in ["New", "Save"] {
            let at = on_bar(&ui, name).rect.center();
            ui.press_at(at, PointerButton::Secondary);
            ui.shot(&format!("toolbar-menu-{name}"));
            let remove = ui.find("Remove from Toolbar").expect(name);
            ui.click_at(remove.rect.center());
            assert!(!names(&ui).contains(&name.to_string()));
        }
    });
}

/// Buttons of a plugin (its commands need Windows), a macro, and a window
/// too narrow for all of them.
#[test]
fn plugins_and_macros() {
    isolated("toolbar::plugins_and_macros", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        let ctx = ui.h.ctx.clone();
        let icon = |c| {
            let image = egui::ColorImage::filled([16, 16], c);
            ctx.load_texture("test", image, Default::default())
        };
        let set = [icon(egui::Color32::RED), icon(egui::Color32::RED)];
        let app = ui.app();
        app.npp.commands = vec![
            ("Plugins: Compare: Set as First".into(), 22100),
            ("Plugins: Compare: Clear".into(), 22101),
            ("Plugins: JSTool: Format".into(), 22102),
        ];
        for (command, tip) in [(22100, "Set as First"), (22102, "Format")] {
            app.npp.toolbar.push(ToolbarButton {
                command,
                tip: tip.into(),
                icons: set.clone(),
            });
        }
        let new = |n: &str| (n.to_string(), Vec::new());
        app.macros.saved = vec![new("First"), new("Second")];
        ui.settle();
        let last = |ui: &Ui, n: usize| {
            let all = names(ui);
            all[all.len() - n..].to_vec()
        };
        assert_eq!(last(&ui, 2), ["Set as First", "Format"]);

        // one more command of a plugin, a macro
        ui.customize();
        ui.search("compare clear");
        ui.in_window("Plugins > Compare > Clear");
        ui.search("macro second");
        ui.in_window("Macro > Second");
        ui.shot("toolbar-plugins");
        assert_eq!(last(&ui, 4), ["Clear", "Second", "Set as First", "Format"]);
        // a plugin's buttons off, those the user added too, and on again
        ui.in_window("Compare (2)");
        assert_eq!(last(&ui, 2), ["Second", "Format"]);
        ui.in_window("Compare (2)");
        assert_eq!(last(&ui, 3), ["Second", "Set as First", "Format"]);
        // one of the plugin's own buttons off
        ui.search("jstool format");
        ui.in_window("Plugins > JSTool > Format");
        assert_eq!(last(&ui, 1), ["Set as First"]);
        ui.in_window("Plugins > JSTool > Format");
        assert_eq!(last(&ui, 1), ["Format"]);
        ui.in_window("Close");

        // the macro is the same one when another before it is deleted
        ui.app().macros.saved.remove(0);
        take_ran();
        let at = on_bar(&ui, "Second").rect.center();
        ui.click_at(at);
        assert_eq!(take_ran(), [crate::macros::ID_MACRO]);

        // too narrow: the rest is in a menu at the end
        let mut ui = Ui::sized(false, &[], vec2(420.0, 700.0));
        let more = on_bar(&ui, "More toolbar buttons");
        assert!(more.rect.right() <= 420.0);
        ui.click_at(more.rect.center());
        ui.shot("toolbar-more");
        assert!(ui.find("Save Current Recorded Macro").is_some());
    });
}

/// Preferences > Toolbar > Customize Buttons, and every plugin's switch.
#[test]
fn opens_from_preferences() {
    isolated("toolbar::opens_from_preferences", || {
        let mut ui = Ui::sized(false, &[], SIZE);
        ui.app().dialogs.open_preference(1, None, 0.0);
        ui.settle();
        ui.shot("toolbar-preferences");
        ui.in_window("Customize Buttons...");
        assert!(ui.dialogs().contains(&crate::toolbar::TITLE.to_string()));
    });
}

/// The colour behind a button's icon: just inside its corner.
fn behind(ui: &Ui, name: &str) -> egui::Color32 {
    let r = on_bar(ui, name).rect;
    let p = ui.picture();
    let at = (r.top() as usize + 3) * p.size[0] + r.left() as usize + 3;
    let [red, green, blue, _] = p.px[at];
    egui::Color32::from_rgb(red, green, blue)
}

#[test]
fn dark_themes_keep_buttons_dark_behind_their_icons() {
    isolated(
        "toolbar::dark_themes_keep_buttons_dark_behind_their_icons",
        || {
            let mut ui = Ui::sized(true, &[], SIZE);
            ui.app().settings.word_wrap = true;
            ui.app().settings.indent_guides = false;
            let mut themes = vec![None];
            themes
                .extend(["Frappé", "Macchiato", "Mocha"].map(|n| Some(format!("Catppuccin {n}"))));
            for name in themes {
                ui.app()
                    .extensions
                    .store
                    .set_theme(name.as_deref())
                    .unwrap();
                ui.settle();
                let t = ui.app().theme;
                assert!(t.is_dark());
                let shot = name.as_deref().unwrap_or("Black").replace(' ', "-");

                // the switched on Word wrap, and Open under the pointer
                let at = on_bar(&ui, "Open").rect.center();
                ui.hover(at);
                ui.settle();
                ui.shot(&format!("toolbar-dark-{shot}"));
                let (on, hot) = (behind(&ui, "Word wrap"), behind(&ui, "Open"));
                assert_eq!(on, t.tool_fill(false), "{shot}");
                assert_eq!(hot, t.tool_fill(true), "{shot}");
                // still told from a button that is off
                assert_eq!(behind(&ui, "Show Indent Guide"), t.bg, "{shot}");
            }
        },
    );
}

/// How many pixels of the toolbar have, about, this hue: the way of the
/// brightest two channels.
fn hues(ui: &Ui) -> (usize, usize) {
    let bar = bar(ui);
    let ppp = ui.h.ctx.pixels_per_point();
    let p = ui.picture();
    let (mut red, mut blue) = (0, 0);
    for b in &bar {
        let r = b.rect * ppp;
        for y in r.top() as usize..r.bottom() as usize {
            for x in r.left() as usize..r.right() as usize {
                let [r, _, b, _] = p.px[y * p.size[0] + x].map(i32::from);
                red += usize::from(r - b > 50);
                blue += usize::from(b - r > 50);
            }
        }
    }
    (red, blue)
}

/// Preferences > Toolbar > Color choice, at the scales a screen or the
/// Interface Zoom can have: the icons have no picture of most of them.
#[test]
fn the_chosen_colour_is_on_the_icons() {
    isolated("toolbar::the_chosen_colour_is_on_the_icons", || {
        let mut wrong = Problems::default();
        for dark in [false, true] {
            let mut ui = Ui::sized(dark, &[], SIZE);
            for zoom in [100, 110, 125, 140, 150, 175] {
                ui.app().interface_zoom = zoom;
                ui.settle();
                for (colour, id) in [
                    ("Red", "IDC_RADIO_RED"),
                    ("Default", "IDC_RADIO_DEFAULTCOLOR"),
                    ("Yellow", "IDC_RADIO_YELLOW"),
                ] {
                    let page = |ui: &mut Ui| {
                        let d = &mut ui.app().dialogs;
                        let i = d.preference_page(crate::window_prefs::TOOLBAR);
                        i.radio("IDC_RADIO_RED")
                    };
                    if zoom == 100 {
                        ui.app().dialogs.open_preference(1, None, 0.0);
                        ui.settle();
                        ui.in_window(colour);
                        ui.app().dialogs.preferences_open = false;
                    } else {
                        // (the window is too small for the dialog here)
                        ui.app()
                            .dialogs
                            .preference_page_mut(crate::window_prefs::TOOLBAR)
                            .texts
                            .insert("radio:IDC_RADIO_RED".into(), id.into());
                    }
                    ui.settle();
                    assert_eq!(page(&mut ui), id);
                    ui.shot(&format!("toolbar-{colour}-{dark}-{zoom}"));
                    let (red, blue) = hues(&ui);
                    let what = format!("dark {dark}, {zoom}%, {colour}: {red} red, {blue} blue");
                    println!("{what}");
                    if colour != "Default" {
                        wrong.check(red > 500 && blue == 0, || what);
                    }
                }
            }
        }
        wrong.finish();
    });
}

/// Preferences > Toolbar > Wrap icons onto more lines: off at first.
#[test]
fn icons_wrap_onto_more_lines() {
    isolated("toolbar::icons_wrap_onto_more_lines", || {
        let mut wrong = Problems::default();
        let mut ui = Ui::sized(false, &[], SIZE);
        let all = names(&ui);
        ui.resize(vec2(420.0, 700.0));
        let few = names(&ui);
        assert_eq!(few.last().unwrap(), "More toolbar buttons");
        ui.resize(SIZE);
        ui.app().dialogs.open_preference(1, None, 0.0);
        ui.settle();
        ui.in_window("Wrap icons onto more lines when the window is too narrow");
        ui.shot("toolbar-wrap-preferences");
        ui.app().dialogs.preferences_open = false;
        ui.settle();
        // there is room: one line as before
        assert_eq!(names(&ui), all);
        for width in [700.0, 420.0, 200.0] {
            ui.resize(vec2(width, 700.0));
            ui.shot(&format!("toolbar-wrap-{width}"));
            let seen = ui.seen();
            let mut last = egui::Rect::NOTHING;
            for name in &all {
                let Some(b) = seen
                    .iter()
                    .filter(|s| s.role == Role::Button && s.label == *name)
                    // (the title bar and the tab bar have a New too)
                    .find(|s| s.rect.height() > 20.0)
                else {
                    wrong.add(format!("{width}: no {name}"));
                    continue;
                };
                let r = b.rect;
                wrong.check(r.left() >= 0.0 && r.right() <= width, || {
                    format!("{width}: {name} sticks out, {r}")
                });
                let after = r.top() >= last.bottom() - 1.0 || r.left() >= last.right() - 1.0;
                wrong.check(after || last == egui::Rect::NOTHING, || {
                    format!("{width}: {name} at {r} is not after {last}")
                });
                last = r;
            }
            let more = seen.iter().any(|s| s.label == "More toolbar buttons");
            wrong.check(!more, || format!("{width}: still a menu at the end"));
            // the first tab and the text are below the last line
            let caret = ui.app().tab().view.caret_rect.expect("a caret");
            wrong.check(caret.top() >= last.bottom(), || {
                format!("{width}: the text is under the toolbar")
            });
        }
        // a button of the last line works, as does its menu
        take_ran();
        let at = ui.find("Print...").or_else(|| ui.find("Print"));
        let at = at.expect("Print").rect.center();
        ui.press_at(at, PointerButton::Secondary);
        assert!(ui.find("Remove from Toolbar").is_some());
        wrong.finish();
    });
}
