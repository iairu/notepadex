//! Macro menu: record what is typed and run in the editor, play it back,
//! save it under a name and shortcut, and run it many times.
//!
//! A macro is a list of steps: text typed, keys pressed in the editor,
//! clipboard operations and menu commands. Playing a macro replays the
//! steps on the current document as the editor would have done.

use crate::app::App;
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
}

#[derive(Debug, Default)]
pub struct Macros {
    pub recording: bool,
    /// The macro recorded last ("Current recorded macro").
    pub current: Vec<Step>,
    /// Macros saved with Save Current Recorded Macro: name and steps.
    pub saved: Vec<(String, Vec<Step>)>,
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
            | cmd::IDM_ABOUT
            | crate::resources::IDM_ABOUT_NPP
            | crate::resources::IDM_ABOUT_ZED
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

    pub fn record_command(&mut self, id: i32) {
        if self.recording && recordable(id) {
            self.current.push(Step::Command(id));
        }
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
    /// Until the caret reaches the end of the document, or a run changes
    /// nothing.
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
            match step {
                // the next step waits for what the script does
                Step::Command(id) if crate::scripts::is_script(*id) => {
                    crate::scripts::run_now(self, ctx, *id)
                }
                Step::Command(id) => self.run_command(ctx, *id),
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
        if crate::huge_view::active(self) {
            crate::huge_view::run_macro(self, ctx, &steps, times);
            return;
        }
        self.tab().doc.begin_undo_group();
        match times {
            Times::Count(n) => {
                for _ in 0..n {
                    self.play_steps(ctx, &steps);
                }
            }
            Times::UntilEnd => {
                // a guard against macros that never reach the end
                for _ in 0..100_000 {
                    let before = {
                        let d = &self.tab().doc;
                        (d.revision(), d.sel.caret)
                    };
                    self.play_steps(ctx, &steps);
                    let d = &self.tab().doc;
                    if d.sel.caret >= d.len_chars() || (d.revision(), d.sel.caret) == before {
                        break;
                    }
                }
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
        m.record_command(cmd::IDM_EDIT_UPPERCASE);
        m.record_command(cmd::IDM_MACRO_STOPRECORDINGMACRO);
        m.stop();
        m.record_command(cmd::IDM_EDIT_LOWERCASE);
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
