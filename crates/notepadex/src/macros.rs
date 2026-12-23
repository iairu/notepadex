//! Macro menu: record what is typed and run in the editor, play it back,
//! save it under a name and shortcut, and run it many times.
//!
//! A macro is a list of steps: text typed, keys pressed in the editor,
//! clipboard operations, menu commands and searches (the buttons of the
//! Find dialog, with their text and options). Playing a macro replays the
//! steps on the current document as the editor would have done.

use crate::app::App;
use crate::find_macro::{Button, FindStep};
use crate::resources::cmd;
use egui::{Event, Key, Modifiers};

/// Command ids of saved macros, as Notepad++ numbers them (`ID_MACRO`).
pub const ID_MACRO: i32 = 20000;
pub const ID_MACRO_LIMIT: i32 = 20500;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Text(String),
    Key(Key, Modifiers),
    Paste(String),
    Cut,
    Command(i32),
    /// A button of the Find dialog.
    Find(FindStep),
}

#[derive(Debug, Default)]
pub struct Macros {
    pub recording: bool,
    /// The macro recorded last ("Current recorded macro").
    pub current: Vec<Step>,
    /// Macros saved with Save Current Recorded Macro: name and steps.
    pub saved: Vec<(String, Vec<Step>)>,
    /// A macro runs until the end of the file: searches do not wrap
    /// around, and one that finds nothing more ends it.
    pub to_end: bool,
    pub ended: bool,
}

/// Whether a command is replayed as part of a macro. The Macro menu's own
/// commands and those that only show a window are left out, as in
/// Notepad++.
fn recordable(id: i32) -> bool {
    !matches!(
        id,
        cmd::IDM_MACRO_STARTRECORDINGMACRO
            | cmd::IDM_MACRO_STOPRECORDINGMACRO
            | cmd::IDC_EDIT_TOGGLEMACRORECORDING
            | cmd::IDM_MACRO_PLAYBACKRECORDEDMACRO
            | cmd::IDM_MACRO_SAVECURRENTMACRO
            | cmd::IDM_MACRO_RUNMULTIMACRODLG
            | cmd::IDM_SETTING_PREFERENCE
            // the search made in the dialog is recorded, not its opening
            | cmd::IDM_SEARCH_FIND
            | cmd::IDM_SEARCH_REPLACE
            | cmd::IDM_SEARCH_FINDINFILES
            | cmd::IDM_SEARCH_MARK
            | cmd::IDM_ABOUT
            | crate::resources::IDM_ABOUT_NPP
            | crate::resources::IDM_ABOUT_ZED
            | crate::resources::IDM_ABOUT_UMLET
            | crate::resources::IDM_ABOUT_DIAGRAMS
            | crate::resources::IDM_SUBMIT_FEEDBACK
            | crate::resources::IDM_TOOL_INTEG_GIST
            | crate::resources::IDM_TOOL_INTEG_WEBHOOK
            | crate::resources::IDM_TOOL_INTEG_SETTINGS
            | crate::resources::IDM_TOOL_INTEG_CLIPPER
    ) && !(ID_MACRO..ID_MACRO_LIMIT).contains(&id)
        && id < crate::app::CMD_ACTIVATE_TAB
}

impl Macros {
    pub fn start(&mut self) {
        self.recording = true;
        self.current.clear();
    }

    pub fn stop(&mut self) {
        self.recording = false;
    }

    /// Records the input events the editor is about to receive.
    pub fn record_input(&mut self, events: &[Event]) {
        if !self.recording {
            return;
        }
        for ev in events {
            match ev {
                Event::Text(t) => self.push_text(t),
                Event::Ime(egui::ImeEvent::Commit(t)) => self.push_text(t),
                Event::Paste(t) => self.current.push(Step::Paste(t.clone())),
                Event::Cut => self.current.push(Step::Cut),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => self.current.push(Step::Key(*key, *modifiers)),
                _ => {}
            }
        }
    }

    fn push_text(&mut self, t: &str) {
        // consecutive typing becomes one step
        if let Some(Step::Text(last)) = self.current.last_mut() {
            last.push_str(t);
        } else {
            self.current.push(Step::Text(t.to_string()));
        }
    }

    /// Records a command run in a huge file, which has a search of its own
    /// ([`crate::huge_view`]).
    pub fn record_huge(&mut self, id: i32) {
        if self.recording && recordable(id) {
            self.current.push(Step::Command(id));
        }
    }

    pub fn record_command(&mut self, id: i32, dialog: &crate::dialog::DialogState) {
        // Search > Find Next / Previous: with the text they look for
        if matches!(id, cmd::IDM_SEARCH_FINDNEXT | cmd::IDM_SEARCH_FINDPREV)
            && !dialog.text("IDFINDWHAT").is_empty()
            && !self.searches_selection()
        {
            self.record_find(FindStep::next(dialog, id == cmd::IDM_SEARCH_FINDPREV));
            return;
        }
        if self.recording && recordable(id) {
            self.current.push(Step::Command(id));
        }
    }

    /// Typed text, as the editor gets it.
    #[cfg(test)]
    pub fn push_typed(&mut self, t: &str) {
        self.push_text(t);
    }

    /// Records a button of the Find dialog.
    pub fn record_find(&mut self, step: FindStep) {
        if self.recording && (!step.find.is_empty() || step.button == Button::ClearMarks) {
            self.current.push(Step::Find(step));
        }
    }

    /// Whether Find Next looks for the word taken by Select and Find Next,
    /// which is another one each time the macro runs.
    fn searches_selection(&self) -> bool {
        let last = self.current.iter().rev().find(|s| {
            matches!(
                s,
                Step::Find(_)
                    | Step::Command(cmd::IDM_SEARCH_SETANDFINDNEXT)
                    | Step::Command(cmd::IDM_SEARCH_SETANDFINDPREV)
            )
        });
        matches!(last, Some(Step::Command(_)))
    }

    /// The steps of macro `index`: 0 is the current recorded macro, then
    /// the saved ones (the order of the Run a Macro Multiple Times list).
    pub fn steps(&self, index: usize) -> Option<Vec<Step>> {
        if index == 0 {
            (!self.current.is_empty()).then(|| self.current.clone())
        } else {
            self.saved.get(index - 1).map(|(_, s)| s.clone())
        }
    }

    /// Names for the Run a Macro Multiple Times list.
    pub fn names(&self) -> Vec<String> {
        let mut out = vec!["Current recorded macro".to_string()];
        out.extend(self.saved.iter().map(|(n, _)| n.clone()));
        out
    }
}

/// How often a macro runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Times {
    Count(usize),
    /// Until the caret reaches the end of the document, a search finds
    /// nothing more, or a run gets no further.
    UntilEnd,
}

/// Types `text` at the caret, over what is there in overtype mode.
pub fn type_text(tab: &mut crate::app::Tab, text: &str) {
    if tab.view.overtype && tab.doc.sel.is_empty() {
        let caret = tab.doc.sel.caret;
        let end = tab.doc.line_end(tab.doc.line_of(caret));
        let over = (caret + text.chars().count()).min(end);
        tab.doc.select(caret, over);
    }
    tab.doc.type_text(text);
    tab.view.desired_col = None;
}

impl App {
    /// Plays `steps` on the current document.
    pub fn play_steps(&mut self, ctx: &egui::Context, steps: &[Step]) {
        if crate::huge_view::active(self) {
            crate::huge_view::play(self, ctx, steps);
            return;
        }
        let settings = self.settings;
        for step in steps {
            if self.macros.ended {
                break;
            }
            match step {
                // the next step waits for what the script does
                Step::Command(id) if crate::scripts::is_script(*id) => {
                    crate::scripts::run_now(self, ctx, *id)
                }
                Step::Command(id) => {
                    self.run_command(ctx, *id);
                    // the next step may need the file
                    crate::saving::wait_all(self);
                }
                Step::Find(step) => {
                    crate::find_ops::play(self, ctx, step);
                }
                Step::Text(t) => type_text(self.tab(), t),
                Step::Paste(t) => self.tab().doc.insert(t),
                Step::Cut => {
                    let doc = &mut self.tab().doc;
                    if !doc.sel.is_empty() {
                        ctx.copy_text(doc.selected_text());
                        doc.insert("");
                    }
                }
                Step::Key(key, modifiers) => {
                    let tab = self.tab();
                    crate::editor::handle_key(
                        &mut tab.doc,
                        &mut tab.view,
                        *key,
                        *modifiers,
                        20,
                        &settings,
                    );
                }
            }
        }
        self.tab().view.reveal_caret = true;
    }

    /// Runs macro `index` (see [`Macros::steps`]) `times` times, as one
    /// undo step.
    pub fn run_macro(&mut self, ctx: &egui::Context, index: usize, times: Times) {
        let Some(steps) = self.macros.steps(index) else {
            return;
        };
        let replaces: Vec<String> = steps
            .iter()
            .filter_map(|s| match s {
                Step::Find(f) if f.asks(self) => Some(f.describe()),
                _ => None,
            })
            .collect();
        if replaces.is_empty() {
            self.run_steps(ctx, &steps, times);
        } else {
            // once, before the first step, however often it runs
            crate::find_ops::confirm_macro(self, steps, times, &replaces);
        }
    }

    pub fn run_steps(&mut self, ctx: &egui::Context, steps: &[Step], times: Times) {
        if crate::huge_view::active(self) {
            crate::huge_view::run_macro(self, ctx, steps, times);
            return;
        }
        self.tab().doc.begin_undo_group();
        match times {
            Times::Count(n) => {
                for _ in 0..n {
                    self.play_steps(ctx, steps);
                }
            }
            Times::UntilEnd => {
                self.macros.to_end = true;
                // a guard against macros that never reach the end
                for _ in 0..100_000 {
                    let place = |app: &mut App| {
                        let tab = app.tab();
                        let caret = tab.doc.sel.caret;
                        (tab.id, caret, tab.doc.len_chars() - caret)
                    };
                    let (tab, caret, rest) = place(self);
                    self.play_steps(ctx, steps);
                    let (new_tab, new_caret, new_rest) = place(self);
                    // nearer to the end, or going up; Replace All, say,
                    // could change the text for ever
                    let further = new_tab != tab || new_rest < rest || new_caret < caret;
                    if self.macros.ended || new_rest == 0 || !further {
                        break;
                    }
                }
                self.macros.to_end = false;
                self.macros.ended = false;
            }
        }
        self.tab().doc.end_undo_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_typing_keys_and_commands() {
        let mut m = Macros::default();
        m.record_input(&[Event::Text("a".into())]);
        assert!(m.current.is_empty(), "nothing is recorded before Start");
        m.start();
        m.record_input(&[
            Event::Text("ab".into()),
            Event::Text("c".into()),
            Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
        ]);
        m.record_command(cmd::IDM_EDIT_UPPERCASE, &Default::default());
        m.record_command(cmd::IDM_MACRO_STOPRECORDINGMACRO, &Default::default());
        m.stop();
        m.record_command(cmd::IDM_EDIT_LOWERCASE, &Default::default());
        assert_eq!(
            m.current,
            vec![
                Step::Text("abc".into()),
                Step::Key(Key::Enter, Modifiers::NONE),
                Step::Command(cmd::IDM_EDIT_UPPERCASE),
            ]
        );
        assert_eq!(m.names(), vec!["Current recorded macro".to_string()]);
        m.saved.push(("Mine".into(), vec![Step::Cut]));
        assert_eq!(m.steps(1), Some(vec![Step::Cut]));
        assert_eq!(m.steps(2), None);
    }
}
