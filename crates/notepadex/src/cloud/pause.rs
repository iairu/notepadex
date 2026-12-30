//! Pausing: the link stays, and nothing is sent or fetched until the user
//! resumes. The tabs are reported to the engine all the same, which keeps
//! what changed for then. It is of the whole device and stays over a
//! restart: a file of the configuration folder says so (`localStorage` in
//! the web app), which every window looks at.

use super::icons::{self, Icon};
use super::Cloud;
use nex_sync::host::{Command, Host};

const NAME: &str = "sync-paused";
/// Seconds between two looks at what another window did.
const LOOK: std::time::Duration = std::time::Duration::from_secs(2);

pub(super) const TEXT: &str =
    "Sync is paused on this device. Changes are sent and fetched when you resume it.";
const PAUSE: &str = "Pause";
const RESUME: &str = "Resume";

#[derive(Default)]
pub(super) struct Pause {
    pub on: bool,
    look: crate::drives::Look<bool>,
}

fn load() -> bool {
    Host::load(NAME).is_some_and(|t| t.trim() == "true")
}

/// When the engine starts, before its first round.
pub(super) fn start(cloud: &mut Cloud, host: &Host) {
    cloud.pause.on = load();
    cloud.pause.look.done();
    host.send(Command::SetPaused { on: cloud.pause.on });
}

fn apply(cloud: &mut Cloud, on: bool) {
    cloud.pause.on = on;
    cloud.send(Command::SetPaused { on });
    // Resumed: at once.
    cloud.next_sync = 0.0;
}

/// Pauses syncing or goes on with it, in every window of this device.
pub(super) fn set(cloud: &mut Cloud, on: bool) {
    if cloud.pause.on == on {
        return;
    }
    Host::save(NAME, if on { "true" } else { "false" });
    cloud.pause.look.done();
    apply(cloud, on);
}

/// Once a frame: another window may have paused or resumed.
pub(super) fn look(cloud: &mut Cloud) {
    let file = crate::app::config_dir().join(format!("{NAME}.json"));
    let was = cloud.pause.on;
    let news = cloud
        .pause
        .look
        .again(&file, LOOK, || move || Some(load()).filter(|on| *on != was));
    if let Some(on) = news {
        apply(cloud, on);
    }
}

/// Beside "Unlink", from right to left.
pub(super) fn buttons(ui: &mut egui::Ui, cloud: &mut Cloud) {
    if cloud.pause.on {
        let resume = ui.add(icons::button(Icon::Sync, RESUME));
        if resume.on_hover_text("Sync goes on at once").clicked() {
            set(cloud, false);
        }
        return;
    }
    let pause = ui.add(icons::button(Icon::Pause, PAUSE)).on_hover_text(
        "Stops syncing on this device until you resume it. It stays linked, and the other \
         devices go on.",
    );
    if pause.clicked() {
        set(cloud, true);
    }
    if ui.add(icons::button(Icon::Sync, "Sync now")).clicked() {
        cloud.next_sync = 0.0;
    }
}

/// The menu of the field in the status bar.
pub(super) fn menu(ui: &mut egui::Ui, cloud: &mut Cloud) {
    let on = cloud.pause.on;
    let text = if on {
        "Resume Cloud Sync"
    } else {
        "Pause Cloud Sync"
    };
    if ui.button(text).clicked() {
        set(cloud, !on);
        ui.close();
    }
}

impl Cloud {
    /// Linked, but paused.
    pub fn is_paused(&self) -> bool {
        self.pause.on && self.status.linked
    }
}
