//! What NotepadEX does when the computer runs short of memory. The system
//! then moves programs to the disk, which makes everything slow, and in the
//! end it stops one of them or refuses it memory, which ends it.
//!
//! nex-helpers looks at the free memory every few seconds, on a thread of
//! its own, and tells two steps apart ([`Shortage`]). At the first, tabs out
//! of sight sleep sooner (crate::sleep), and what was kept only to be fast
//! the next time goes: AI, speech and text recognition models, and pictures
//! and diagrams of previews that are not on screen. When the computer is
//! almost out of memory, all tabs out of sight sleep at once, also those with
//! long unsaved texts, and the rules of the grammar checker go. If that is
//! not enough, the largest helper program is stopped (crate::helpers).
//!
//! Nothing is lost by it: texts are packed, and the rest is read or worked
//! out again when it is wanted.

use crate::app::App;
use nex_helpers::Shortage;
use std::time::Duration;

/// Seconds after which it is done again while memory stays short.
const AGAIN: f64 = 60.0;
/// A model used within this time is in use: it would only be loaded again,
/// which takes even more.
const IN_USE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct State {
    started: bool,
    /// What it was when things were last let go of, and when that was.
    freed: Option<(Shortage, f64)>,
    /// In place of what the computer has.
    #[cfg(test)]
    pub short: Shortage,
}

/// How short of memory the computer is.
pub fn short(app: &App) -> Shortage {
    #[cfg(test)]
    {
        app.low_memory.short
    }
    #[cfg(not(test))]
    {
        let _ = app;
        nex_helpers::short()
    }
}

/// Every frame. A frame is drawn when the shortage begins, grows or ends
/// (crate::helpers asks for that).
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !std::mem::replace(&mut app.low_memory.started, true) && !cfg!(test) {
        nex_helpers::watch_memory();
    }
    let short = short(app);
    if short == Shortage::None {
        app.low_memory.freed = None;
        return;
    }
    let now = ctx.input(|i| i.time);
    if let Some((then, at)) = app.low_memory.freed {
        let left = at + AGAIN - now;
        if short <= then && left > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(left));
            return;
        }
    }
    app.low_memory.freed = Some((short, now));
    ctx.request_repaint_after(Duration::from_secs_f64(AGAIN));
    let_go(app, ctx, short);
    crate::sleep::give_back();
}

fn let_go(app: &mut App, ctx: &egui::Context, short: Shortage) {
    crate::offline::free(IN_USE);
    crate::ocr::free();
    crate::dictation::free(app);
    crate::md_images::free(ctx);
    crate::md_mermaid::free(ctx);
    crate::md_math::free(ctx);
    if short == Shortage::Scarce {
        crate::grammar::free(app);
    }
}
