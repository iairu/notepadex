//! "Save file ... ?" as a box of the system, when a document with unsaved
//! changes closes: Notepad++'s message box with Yes, No and Cancel, and its
//! `IDD_DOSAVEORNOTBOX` with "Yes to all" and "No to all" when several do.
//!
//! On Windows. Elsewhere, and in the interface tests, which press what is
//! drawn, NotepadEX draws the question itself (`App::pump_close_queue`).

/// Whether the question is a box of the system here.
pub const OF_SYSTEM: bool = cfg!(all(windows, not(test)));

#[cfg(all(windows, not(test)))]
pub use shown::{answer, SaveBox};

#[cfg(not(all(windows, not(test))))]
pub use none::{answer, SaveBox};

#[cfg(not(all(windows, not(test))))]
mod none {
    use crate::app::{App, SaveOrNot};

    pub enum SaveBox {}

    pub fn answer(
        _: &mut App,
        _: &egui::Context,
        _: usize,
        _: Option<SaveBox>,
    ) -> Option<SaveOrNot> {
        None
    }
}

#[cfg(all(windows, not(test)))]
mod shown {
    use crate::app::{App, SaveOrNot, SAVE_OR_NOT};
    use crate::native_lang;
    use crate::resources::cmd::IDC_DOSAVEORNOTTEXT;
    use rfd::question::{Ask, Question};
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDIGNORE, IDNO, IDRETRY, IDYES};

    /// The box that is open.
    pub struct SaveBox {
        /// The document it asks about.
        tab: u64,
        question: Question,
    }

    /// Asks whether to save tab `i`, the one in front. `open` is the box
    /// that was there in the last frame. None as long as there is no answer.
    pub fn answer(
        app: &mut App,
        ctx: &egui::Context,
        i: usize,
        open: Option<SaveBox>,
    ) -> Option<SaveOrNot> {
        let tab = app.tabs[i].id;
        if let Some(open) = open.filter(|b| b.tab == tab) {
            let Some(id) = open.question.answer() else {
                app.save_box = Some(open);
                return None;
            };
            return Some(match id {
                IDYES => SaveOrNot::Yes,
                IDNO => SaveOrNot::No,
                IDRETRY => SaveOrNot::YesToAll,
                IDIGNORE => SaveOrNot::NoToAll,
                _ => SaveOrNot::Cancel,
            });
        }
        // the user sees what it is about: the window comes back first
        let minimized = ctx.input(|i| i.viewport().minimized) == Some(true);
        if minimized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        }
        if minimized || crate::leaving::gone(app) {
            ctx.request_repaint();
            return None;
        }
        let (owner, others) = crate::os_window::owner_of_a_box()?;
        let mut buttons = vec![(IDYES, "&Yes"), (IDNO, "&No"), (IDCANCEL, "&Cancel")];
        if app.unsaved_in_close_queue() > 1 {
            buttons.extend([(IDRETRY, "Yes to &all"), (IDIGNORE, "N&o to all")]);
        }
        let label = |id, text| native_lang::control(SAVE_OR_NOT, id, text).into_owned();
        let ask = Ask {
            owner,
            others,
            title: native_lang::title("Save").into_owned(),
            text: label(IDC_DOSAVEORNOTTEXT, "Save file \"$STR_REPLACE$\" ?")
                .replace("$STR_REPLACE$", &app.tabs[i].full_name()),
            buttons: (buttons.into_iter())
                .map(|(id, text)| (id, label(id, text)))
                .collect(),
        };
        let ctx = ctx.clone();
        let question = Question::new(ask, move || ctx.request_repaint());
        app.save_box = Some(SaveBox { tab, question });
        None
    }
}
