//! How far a sync is, in the Cloud Sync window. The first one after the
//! sign-in, and the first after a start, can take minutes.

use super::icons::{self, Icon};
use super::Cloud;
use nex_sync::{Progress, Step};

/// What a round is busy with, in seconds of the window's clock.
pub(super) struct Working {
    now: Progress,
    /// The first news of the round, and the last.
    since: f64,
    moved: f64,
    /// How far the bar is: it never goes back within a round.
    part: f32,
}

/// Seconds without any news after which a restart is recommended. (A large
/// file can take that long, so the round goes on meanwhile.)
const SILENT: f64 = 20.0;
/// Seconds a later round takes before it shows a bar.
const LATER: f64 = 1.5;

/// The part of the bar that belongs to a step.
fn range(step: Step) -> (f32, f32) {
    match step {
        Step::Credentials => (0.02, 0.05),
        Step::SigningIn => (0.05, 0.08),
        Step::Connecting => (0.08, 0.1),
        Step::Listing => (0.1, 0.2),
        Step::Settings => (0.2, 0.4),
        Step::Sessions => (0.4, 0.6),
        Step::Documents => (0.6, 0.9),
        Step::Files => (0.9, 0.98),
    }
}

fn part(p: Progress) -> f32 {
    let (from, to) = range(p.step);
    let done = match p.total {
        // Its end is not known: always closer to it.
        0 => 1.0 - 1.0 / (1.0 + p.done as f32 / 500.0),
        total => (p.done as f32 / total as f32).min(1.0),
    };
    from + (to - from) * done
}

fn text(p: Progress) -> String {
    let what = match p.step {
        Step::Credentials => {
            return "Reading the sign-in from the system's credential store, which may ask for a \
                    password..."
                .into()
        }
        Step::SigningIn => return "Signing in...".into(),
        Step::Connecting => return crate::native_lang::ui("Connecting...").into_owned(),
        Step::Listing if p.done == 0 => return "Looking at what is in the cloud...".into(),
        Step::Listing => {
            return format!(
                "Looking at what is in the cloud: {} files so far...",
                p.done
            )
        }
        Step::Files if p.done == 0 => return "Syncing files...".into(),
        Step::Files => return format!("Syncing files: {} done...", p.done),
        Step::Settings => "settings",
        Step::Sessions => "sessions",
        Step::Documents => "documents",
    };
    let at = (p.done + 1).min(p.total);
    crate::said!("Syncing {what}: {at} of {}...", p.total)
}

pub(super) fn arrived(cloud: &mut Cloud, now: Progress, time: f64) {
    let before = cloud.working.as_ref();
    cloud.working = Some(Working {
        now,
        since: before.map_or(time, |w| w.since),
        moved: time,
        part: before.map_or(0.0, |w| w.part).max(part(now)),
    });
}

fn bar(ui: &mut egui::Ui, part: f32) {
    let bar = egui::ProgressBar::new(part)
        .desired_width(ui.available_width())
        .desired_height(6.0)
        .corner_radius(2)
        .fill(ui.visuals().hyperlink_color);
    let bar = ui.add(bar);
    crate::a11y::rename(&bar, "Sync progress");
}

/// The first sync: after the sign-in, or after a start.
pub(super) fn first_ui(ui: &mut egui::Ui, cloud: &mut Cloud) {
    let provider = cloud.active.unwrap_or_default();
    if cloud.signed_in {
        let fine = icons::fine(ui);
        let text = format!("Signed in to {provider}. The first sync can take a few minutes.");
        icons::line(ui, Icon::Check, fine, text);
        ui.add_space(4.0);
    }
    let time = ui.input(|i| i.time);
    let working = cloud.working.as_ref();
    bar(ui, working.map_or(0.0, |w| w.part));
    ui.label(working.map_or_else(
        || crate::native_lang::ui("Starting...").into_owned(),
        |w| text(w.now),
    ));
    let Some(working) = working else {
        return;
    };
    let silent = time - working.moved;
    if silent < SILENT {
        let wait = std::time::Duration::from_secs_f64(SILENT - silent);
        ui.ctx().request_repaint_after(wait);
    } else if !cfg!(target_arch = "wasm32") {
        ui.add_space(4.0);
        let text = "This takes longer than usual. If it does not go on, restart NotepadEX.";
        cloud.restart |= restart_ui(ui, text);
    }
}

/// What the round that runs is busy with.
pub(super) fn step(cloud: &Cloud) -> Option<Step> {
    cloud.working.as_ref().map(|w| w.now.step)
}

/// The same in words.
pub(super) fn now(cloud: &Cloud) -> Option<String> {
    cloud.working.as_ref().map(|w| text(w.now))
}

/// The same for a later round, once it takes a while.
pub(super) fn later(cloud: &Cloud, time: f64) -> Option<String> {
    let working = cloud.working.as_ref()?;
    (time - working.since >= LATER).then(|| text(working.now))
}

/// A later round that takes a while. False: there is none.
pub(super) fn later_ui(ui: &mut egui::Ui, cloud: &Cloud) -> bool {
    let Some(working) = &cloud.working else {
        return false;
    };
    let took = ui.input(|i| i.time) - working.since;
    if took < LATER {
        let wait = std::time::Duration::from_secs_f64(LATER - took);
        ui.ctx().request_repaint_after(wait);
        return false;
    }
    bar(ui, working.part);
    ui.label(text(working.now));
    true
}

/// A recommendation to restart, with the button for it. True: pressed.
pub(super) fn restart_ui(ui: &mut egui::Ui, text: &str) -> bool {
    let weak = ui.visuals().weak_text_color();
    icons::line(ui, Icon::Sync, weak, text);
    ui.button("Restart NotepadEX").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_only_goes_on() {
        let steps = [
            (Step::SigningIn, 0, 0),
            (Step::Listing, 0, 0),
            (Step::Listing, 4000, 0),
            (Step::Settings, 0, 3),
            (Step::Settings, 2, 3),
            (Step::Sessions, 0, 140),
            (Step::Sessions, 139, 140),
            (Step::Documents, 0, 1),
            (Step::Files, 0, 0),
            (Step::Files, 90, 0),
        ];
        let mut cloud = Cloud::default();
        let mut last = 0.0;
        for (at, (step, done, total)) in steps.into_iter().enumerate() {
            arrived(&mut cloud, Progress::new(step, done, total), at as f64);
            let working = cloud.working.as_ref().unwrap();
            assert!(working.part > last && working.part < 1.0, "{step:?}");
            assert_eq!((working.since, working.moved), (0.0, at as f64));
            last = working.part;
        }
        let shown = text(Progress::new(Step::Sessions, 11, 140));
        assert_eq!(shown, "Syncing sessions: 12 of 140...");
    }
}
