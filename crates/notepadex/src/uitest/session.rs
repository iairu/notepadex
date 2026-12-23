//! The session while a large unsaved document is typed in: it is written
//! aside, and what is stored is always the text of one moment.

use super::driver::Ui;
use egui::vec2;
use nex_session::store::Store;
use std::time::{Duration, Instant};

/// Stores the session of `ui`, whose window started without one.
fn keep_session(ui: &mut Ui) {
    let launch = crate::platform::Launch::parse(vec!["-multiInst".into()]);
    ui.app().session.persist = true;
    crate::platform::startup(ui.app(), &egui::Context::default(), &launch);
}

/// The text stored of the first document.
fn stored(ui: &mut Ui) -> Option<String> {
    let id = ui.app().session.id.clone();
    let session = Store::open_default().unwrap().load(&id)?;
    session.tabs.into_iter().next()?.text
}

/// Draws until the session begins (or ends) being written.
fn until_writing(ui: &mut Ui, writing: bool) {
    let began = Instant::now();
    while ui.app().session.is_writing() != writing {
        assert!(began.elapsed() < Duration::from_secs(60), "{writing}");
        ui.frame();
    }
}

#[test]
fn written_aside() {
    super::isolated("session::written_aside", || {
        let file = super::work_dir().join("large.txt");
        std::fs::write(&file, "0123456789abcde\n".repeat(20 << 16)).unwrap();
        let mut ui = Ui::sized(false, &[file], vec2(1000.0, 700.0));
        keep_session(&mut ui);
        until_writing(&mut ui, true);
        until_writing(&mut ui, false);

        ui.app().tabs[0].doc.insert("first ");
        let first = ui.text();
        until_writing(&mut ui, true);
        // the window goes on meanwhile, and what is typed now is not in it
        ui.app().tabs[0].doc.insert("second ");
        crate::session::finish_writing(ui.app());
        assert!(stored(&mut ui) == Some(first));
        // it is stored next
        let second = ui.text();
        until_writing(&mut ui, false);
        until_writing(&mut ui, true);
        until_writing(&mut ui, false);
        assert!(stored(&mut ui).as_ref() == Some(&second));

        // the window closes while an older text is being written
        ui.app().tabs[0].doc.insert("third ");
        until_writing(&mut ui, true);
        ui.app().tabs[0].doc.insert("fourth ");
        let last = ui.text();
        assert!(crate::platform::closing(ui.app(), false));
        assert!(stored(&mut ui) == Some(last));
    });
}
