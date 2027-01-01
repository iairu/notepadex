//! The question before a tool is installed: a field of the status bar, and
//! what it opens.

use super::driver::{Seen, Ui};
use super::{isolated, work_dir};
use crate::lsp_features::{ask_install, Offered};
use egui::accesskit::Role;

/// No such server: Install downloads nothing.
const TOOL: &str = "toy-server";
const FIELD: &str = "Install toy-server?";

fn button(ui: &Ui, label: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .find(|s| s.role == Role::Button && s.label == label)
}

fn press(ui: &mut Ui, label: &str) {
    let at = button(ui, label).unwrap_or_else(|| panic!("no button {label:?}"));
    ui.click_at(at.rect.center());
    ui.settle();
}

fn offer(ui: &mut Ui, tool: &str, open: bool) {
    let ctx = ui.h.ctx.clone();
    let of = Offered::Server(tool.into());
    let from = format!("{tool} 1.0 from example.com");
    ask_install(ui.app(), &ctx, of, &from, open);
    ui.settle();
}

#[test]
fn waits_in_the_status_bar() {
    isolated("install_offer::waits_in_the_status_bar", || {
        let file = work_dir().join("a.txt");
        std::fs::write(&file, "").unwrap();
        let mut ui = Ui::sized(true, &[file], egui::vec2(1200.0, 700.0));
        offer(&mut ui, TOOL, false);
        offer(&mut ui, "other-server", false);
        // nothing opens, and typing goes on
        assert!(button(&ui, "Not Now").is_none());
        assert!(button(&ui, FIELD).is_some());
        assert!(button(&ui, "Install other-server?").is_none());
        ui.click_at(egui::pos2(500.0, 300.0));
        ui.type_text("typing");
        assert_eq!(ui.text(), "typing");
        // a click opens it above the bar; a click elsewhere is no answer
        press(&mut ui, FIELD);
        let install = button(&ui, "Install").expect("the popup is open");
        assert!(install.rect.bottom() < button(&ui, FIELD).unwrap().rect.top());
        ui.shot("install-offer");
        ui.click_at(egui::pos2(500.0, 200.0));
        ui.settle();
        assert!(button(&ui, "Install").is_none());
        assert!(button(&ui, FIELD).is_some());
        // answered: the next one waits, closed
        press(&mut ui, FIELD);
        press(&mut ui, "Install");
        assert!(button(&ui, FIELD).is_none());
        assert!(button(&ui, "Install other-server?").is_some());
        assert!(button(&ui, "Not Now").is_none());
        press(&mut ui, "Install other-server?");
        press(&mut ui, "Not Now");
        assert!(button(&ui, "Install other-server?").is_none());
        // the user waits for this one; asked again, it is there once
        offer(&mut ui, TOOL, true);
        assert!(button(&ui, "Not Now").is_some());
        offer(&mut ui, TOOL, true);
        press(&mut ui, "Not Now");
        assert!(button(&ui, FIELD).is_none());
    });
}

#[test]
fn is_a_window_without_the_bar() {
    isolated("install_offer::is_a_window_without_the_bar", || {
        // no room in the bar
        let mut ui = Ui::sized(true, &[], egui::vec2(780.0, 600.0));
        // it comes just after a click in the text, which keeps the keyboard
        ui.click_at(egui::pos2(300.0, 200.0));
        offer(&mut ui, TOOL, false);
        assert!(button(&ui, FIELD).is_none());
        assert!(button(&ui, "Not Now").is_some());
        ui.type_text("typing");
        assert_eq!(ui.text(), "typing", "{}", ui.keyboard());
        press(&mut ui, "Not Now");
        assert!(button(&ui, "Not Now").is_none());
        ui.type_text(" on");
        assert_eq!(ui.text(), "typing on", "{}", ui.keyboard());
        // no bar
        ui.app()
            .dialogs
            .preference_page_mut("General")
            .set_checked("IDC_CHECK_HIDESTATUSBAR", true);
        offer(&mut ui, TOOL, false);
        ui.shot("install-offer-window");
        // it opened by itself: Zed's registry is not asked before a click
        assert!(ui.seen().iter().any(|s| s.label == "Other ways to get it"));
        assert!(button(&ui, "Browse Zed Extensions...").is_none());
        press(&mut ui, "Not Now");
        assert!(button(&ui, "Not Now").is_none());
    });
}
