//! How syncing goes, as a small field of the status bar: a cloud with a mark
//! beside it. It is there only while cloud sync is on.

use super::icons::{self, Icon};
use super::{ago, encryption, pause, progress, Cloud};
use crate::app::App;
use egui::{pos2, vec2, Rect, Sense, Stroke};
use nex_sync::Step;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tone {
    /// All is well.
    Fine,
    /// It goes on by itself.
    Weak,
    Warning,
    Error,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct State {
    pub icon: Icon,
    pub tone: Tone,
    pub text: String,
}

fn state(icon: Icon, tone: Tone, text: impl Into<String>) -> State {
    let text = text.into();
    State { icon, tone, text }
}

/// How things are with a linked service, for the Cloud Sync window too.
pub(super) fn linked(cloud: &Cloud) -> State {
    let status = &cloud.status;
    if cloud.pause.on {
        return state(Icon::Pause, Tone::Warning, pause::TEXT);
    }
    if let Some(e) = &status.last_error {
        return state(Icon::Warning, Tone::Error, e.as_str());
    }
    if let Some((icon, text)) = encryption::status_line(status.encryption) {
        let tone = match icon {
            Icon::Sync => Tone::Weak,
            _ => Tone::Warning,
        };
        return state(icon, tone, text);
    }
    if !status.held.is_empty() {
        let text = "Some files in the cloud are missing or old. See below.";
        return state(Icon::Warning, Tone::Warning, text);
    }
    // (typed, and not handed to the engine yet)
    let typed = cloud.session.is_some()
        && cloud.settings.choices.documents
        && cloud.tracked.values().any(|t| t.changed.is_some());
    if status.pending > 0 || typed {
        return state(Icon::Sync, Tone::Weak, "Sending changes...");
    }
    if status.files_left > 0 {
        return state(Icon::Sync, Tone::Weak, "Syncing files...");
    }
    state(Icon::Check, Tone::Fine, "Everything is up to date.")
}

/// What the status bar shows; `None` while cloud sync is off.
pub(super) fn shown(cloud: &Cloud, now: f64) -> Option<State> {
    if cloud.status.linked {
        // A look at the cloud every few seconds is no news; a round that
        // takes a while is.
        let round = progress::later(cloud, now).filter(|_| !cloud.pause.on);
        if let Some(text) = round {
            return Some(state(Icon::Sync, Tone::Weak, text));
        }
        let mut state = linked(cloud);
        // (the window has them below, the status bar has not)
        state.text = state.text.replace(" See below.", "");
        return Some(state);
    }
    if cloud.lost {
        let text = cloud.link_error.as_deref();
        let text = text.unwrap_or("The link has ended.");
        return Some(state(Icon::Warning, Tone::Error, text));
    }
    // The first round after a start or a sign-in. These steps come only
    // with a link.
    let working = progress::step(cloud).filter(|s| {
        cloud.signed_in || !matches!(s, Step::SigningIn | Step::Credentials) && !cloud.ready
    });
    (cloud.signed_in || working.is_some()).then(|| {
        let text = progress::now(cloud)
            .unwrap_or_else(|| crate::native_lang::ui("Starting...").into_owned());
        state(Icon::Sync, Tone::Weak, text)
    })
}

/// Draws the field; a click opens the Cloud Sync window.
pub fn field(app: &mut App, ui: &mut egui::Ui) {
    let cloud = &app.cloud;
    let Some(state) = shown(cloud, ui.input(|i| i.time)) else {
        return;
    };
    let provider = cloud.active.unwrap_or_default();
    let t = &app.theme;
    let (rect, resp) = ui.allocate_exact_size(vec2(38.0, 18.0), Sense::click());
    let spoken = crate::said!("Cloud Sync, {provider}: {}", state.text);
    crate::a11y::button(&resp, &spoken);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 2.0, t.hot_bg);
    }
    let line = Stroke::new(1.0, t.line);
    ui.painter().vline(rect.left(), rect.y_range(), line);
    let square = |x: f32, size: f32| {
        let min = pos2(rect.left() + x, rect.center().y - size / 2.0);
        Rect::from_min_size(min, vec2(size, size))
    };
    let colour = match state.tone {
        Tone::Fine => icons::fine(ui),
        Tone::Weak => t.text,
        Tone::Warning => ui.visuals().warn_fg_color,
        Tone::Error => ui.visuals().error_fg_color,
    };
    icons::paint(ui.painter(), square(5.0, 15.0), Icon::Cloud, t.text);
    icons::paint(ui.painter(), square(22.0, 11.0), state.icon, colour);
    let synced = cloud.status.last_sync_ms.filter(|_| cloud.status.linked);
    let resp = resp.on_hover_ui(|ui| {
        ui.strong(crate::said!("Cloud Sync: {provider}"));
        ui.label(&state.text);
        if let Some(ms) = synced {
            ui.label(crate::said!("Last synced: {}", ago(ms)));
        }
    });
    if cloud.status.linked {
        resp.context_menu(|ui| pause::menu(ui, &mut app.cloud));
    }
    if resp.clicked() {
        app.pending_commands.push(super::CMD_CLOUD_SYNC);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_sync::{Encryption, Progress};

    #[test]
    fn what_is_shown() {
        let mut cloud = Cloud::default();
        let look = |cloud: &Cloud, now| shown(cloud, now).map(|s| (s.icon, s.tone));
        // off, and while the credential store is asked
        assert_eq!(shown(&cloud, 0.0), None);
        progress::arrived(&mut cloud, Progress::new(Step::Credentials, 0, 0), 0.0);
        assert_eq!(shown(&cloud, 0.0), None);
        // the first round, at once
        progress::arrived(&mut cloud, Progress::new(Step::Listing, 0, 0), 0.0);
        let busy = Some((Icon::Sync, Tone::Weak));
        assert_eq!(look(&cloud, 0.0), busy);
        cloud.working = None;
        cloud.ready = true;
        assert_eq!(shown(&cloud, 0.0), None);

        cloud.status.linked = true;
        let fine = Some((Icon::Check, Tone::Fine));
        assert_eq!(look(&cloud, 0.0), fine);
        // a later round only when it takes a while
        progress::arrived(&mut cloud, Progress::new(Step::Listing, 0, 0), 10.0);
        assert_eq!(look(&cloud, 10.5), fine);
        assert_eq!(look(&cloud, 13.0), busy);
        cloud.working = None;
        cloud.status.pending = 1;
        assert_eq!(look(&cloud, 0.0), busy);
        cloud.status.pending = 0;
        cloud.status.files_left = 1;
        assert_eq!(look(&cloud, 0.0), busy);
        cloud.status.encryption = Encryption::Locked;
        assert_eq!(look(&cloud, 0.0), Some((Icon::Lock, Tone::Warning)));
        assert!(!shown(&cloud, 0.0).unwrap().text.contains("below"));
        cloud.status.last_error = Some("no connection".into());
        let wrong = Some((Icon::Warning, Tone::Error));
        assert_eq!(look(&cloud, 0.0), wrong);

        // paused, whatever was before
        cloud.pause.on = true;
        progress::arrived(&mut cloud, Progress::new(Step::Listing, 0, 0), 20.0);
        let paused = Some((Icon::Pause, Tone::Warning));
        assert_eq!(look(&cloud, 30.0), paused);
        cloud.pause.on = false;
        cloud.working = None;

        // the service ended the link
        cloud.status = Default::default();
        cloud.lost = true;
        assert_eq!(look(&cloud, 0.0), wrong);
    }
}
