//! Preferences > Integrations: what is kept as a password, and Chrome.

use super::driver::Ui;
use super::{isolated, take_outside, work_dir};
use crate::integrations::{API_TOKEN, CHROME, PAGE};
use crate::passwords::{read, Kept};
use crate::resources::cmd::IDM_VIEW_IN_CHROME;
use std::time::{Duration, Instant};

#[test]
fn the_token_and_chrome_are_kept_out_of_the_settings() {
    isolated(
        "integrations::the_token_and_chrome_are_kept_out_of_the_settings",
        || {
            let file = work_dir().join("page.html");
            std::fs::write(&file, "<p>Hello</p>").unwrap();
            let mut ui = Ui::sized(false, &[file.clone()], egui::vec2(1000.0, 900.0));
            let view = |ui: &mut Ui| {
                take_outside();
                ui.app().pending_commands.push(IDM_VIEW_IN_CHROME);
                ui.settle();
                take_outside()
            };
            let path = file.display();
            assert_eq!(view(&mut ui), [format!("browser {path}")]);
            let set = |ui: &mut Ui, token: &str, chrome: &str| {
                let page = ui.app().dialogs.preference_page_mut(PAGE);
                page.set_text(API_TOKEN, token);
                page.set_text(CHROME, chrome);
                let kept = |t: &str| match t {
                    "" => Kept::Nothing,
                    t => Kept::Is(t.to_string()),
                };
                let end = Instant::now() + Duration::from_secs(20);
                while read("github-api-token") != kept(token)
                    || read("chrome-program") != kept(chrome)
                {
                    assert!(Instant::now() < end, "not stored");
                    std::thread::sleep(Duration::from_millis(20));
                    ui.frame();
                }
            };
            set(&mut ui, "FAKE SECRET", "/opt/my chrome/chrome");
            assert_eq!(
                view(&mut ui),
                [format!("browser /opt/my chrome/chrome {path}")]
            );
            drop(ui);
            for file in ["config.xml", "settings.json"] {
                let text = std::fs::read_to_string(crate::app::config_dir().join(file));
                let text = text.unwrap_or_default();
                assert!(!text.contains("FAKE SECRET"), "{file}");
                assert!(!text.contains("my chrome"), "{file}");
            }
            // the next start has them, and they can be taken away again
            let mut ui = Ui::sized(false, &[file.clone()], egui::vec2(1000.0, 900.0));
            let page = ui.app().dialogs.preference_page(PAGE);
            assert_eq!(page.text(API_TOKEN), "FAKE SECRET");
            assert_eq!(page.text(CHROME), "/opt/my chrome/chrome");
            let at = crate::dialogs::PREFERENCE_PAGES
                .iter()
                .position(|(title, _)| *title == PAGE);
            ui.app().dialogs.open_preference(at.unwrap(), None, 0.0);
            ui.settle();
            ui.shot("integrations-page");
            ui.app().dialogs.preferences_open = false;
            ui.settle();
            set(&mut ui, "", "");
            assert_eq!(view(&mut ui), [format!("browser {path}")]);
        },
    );
}
