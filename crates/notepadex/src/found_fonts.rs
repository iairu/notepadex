//! Fonts of the system for characters that NotepadEX's own fonts lack:
//! emoji, arrows, Chinese, Arabic.
//!
//! The system has to list its fonts before one can be found, which takes as
//! long as the system likes. eframe's own provider makes the window wait for
//! that, so one emoji in a document could hold up the whole start. This one
//! lists them on another thread. Until it is done such characters are drawn as boxes, and
//! then the window is drawn again with their fonts.

use egui::{Context, FallbackRequest, FontInsert, FontProvider};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct State {
    /// None while the fonts are being listed.
    system: Option<Arc<dyn FontProvider>>,
    /// A character was asked for meanwhile: egui does not ask again by
    /// itself.
    missed: bool,
}

#[derive(Clone, Default)]
struct Found(Arc<Mutex<State>>);

impl Found {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The fonts are listed: true when characters are waiting for them.
    fn ready(&self, system: Arc<dyn FontProvider>) -> bool {
        let mut state = self.state();
        state.system = Some(system);
        std::mem::take(&mut state.missed)
    }
}

impl FontProvider for Found {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let system = {
            let mut state = self.state();
            state.missed |= state.system.is_none();
            state.system.clone()
        };
        system?.font_for(request)
    }
}

/// From here on `ctx` finds the system's fonts. In place of eframe's
/// `system_font_fallback`.
pub fn install(ctx: &Context) {
    start(ctx, || {
        let system = egui_system_font_provider::SystemFontProvider::new();
        // the first question waits until they are listed
        let _ = system.font_for(&FallbackRequest {
            cluster: "\u{2713}",
            family: &egui::FontFamily::Proportional,
        });
        Arc::new(system)
    });
}

fn start(ctx: &Context, list: impl FnOnce() -> Arc<dyn FontProvider> + Send + 'static) {
    let found = Found::default();
    ctx.add_font_provider(Arc::new(found.clone()));
    let ctx = ctx.clone();
    // without a thread the boxes stay, and nothing else is wrong
    let _ = std::thread::Builder::new()
        .name("system fonts".into())
        .spawn(move || {
            let waited = found.ready(list());
            crate::startup::mark("system fonts listed");
            if waited {
                // egui forgets what it did not find
                ctx.set_font_providers(vec![Arc::new(found)]);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    /// The window is drawn while the fonts are still being listed, and has
    /// the characters once they are.
    #[test]
    fn the_window_does_not_wait_for_the_fonts() {
        const HAN: char = '\u{65e5}';
        let ctx = Context::default();
        let (go, wait) = channel::<()>();
        let (asked, was_asked) = channel::<()>();
        let asked = Mutex::new(asked);
        start(&ctx, move || {
            wait.recv().unwrap();
            Arc::new(move |_: &FallbackRequest<'_>| -> Option<FontInsert> {
                let _ = asked.lock().unwrap().send(());
                None
            })
        });
        let draw = || {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                ui.label(HAN.to_string());
            });
            // egui wants to be told that nobody draws it
            out.textures_delta.clear();
        };
        let began = Instant::now();
        draw();
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(was_asked.try_recv().is_err(), "nobody listed them yet");
        go.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while was_asked.try_recv().is_err() {
            assert!(Instant::now() < until, "never asked again");
            draw();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
