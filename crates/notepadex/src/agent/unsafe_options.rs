//! What the agent does not do, unless the user allows it: each option is
//! off until its phrase is typed, letter by letter, in the window
//! Preferences > AI Agent > Unsafe Options.
//!
//! What was allowed is kept with the API keys ([`super::secrets`]), not in
//! `agent.json` or `settings.json`: nobody can turn an option on by
//! changing a settings file, and it does not come along to another
//! computer with synced settings.

use super::{secrets, Agent};
use crate::app::App;
use crate::native_lang::ui as tr;
use egui::{Event, Key, RichText};
use std::sync::Mutex;

pub const TITLE: &str = "Unsafe Options";
const ACCOUNT: &str = "agent-unsafe-options";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    /// External agents' requests for permission are answered with "allow".
    AllowRequests,
    /// API keys are in `apiKeys.json`, not in the credential store.
    PlainKeys,
    /// The agent's changes go over unsaved edits, and Reject over later ones.
    Overwrite,
    /// `@` attaches files with secrets, and files outside the project.
    SendSecrets,
}

impl Risk {
    pub const ALL: [Risk; 4] = [
        Risk::AllowRequests,
        Risk::PlainKeys,
        Risk::Overwrite,
        Risk::SendSecrets,
    ];

    fn id(self) -> &'static str {
        match self {
            Risk::AllowRequests => "allow-requests",
            Risk::PlainKeys => "plain-keys",
            Risk::Overwrite => "overwrite",
            Risk::SendSecrets => "send-secrets",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Risk::AllowRequests => "Allow every request of external agents",
            Risk::PlainKeys => "Keep API keys as plain text",
            Risk::Overwrite => "Let agents overwrite my edits",
            Risk::SendSecrets => "Let @ attach files with passwords",
        }
    }

    fn danger(self) -> &'static str {
        match self {
            Risk::AllowRequests => "External agents run commands and change or delete files without asking you.",
            Risk::PlainKeys => "Keys move to apiKeys.json in the settings folder. Every program you run can read them, and they are copied along when that folder is synced or backed up.",
            Risk::Overwrite => "While an agent works, a file it changes on disk replaces the open document, unsaved edits included: they cannot be brought back. Reject also takes back what you typed after the agent.",
            Risk::SendSecrets => "@file and @selection send passwords and keys to the model as they are, and files from outside the project too.",
        }
    }

    /// What has to be typed. The same in every language.
    pub fn phrase(self) -> &'static str {
        match self {
            Risk::AllowRequests => "allow every request",
            Risk::PlainKeys => "store my keys as plain text",
            Risk::Overwrite => "overwrite my edits",
            Risk::SendSecrets => "send my passwords",
        }
    }

    /// Whether it means anything here.
    fn applies(self) -> bool {
        match self {
            Risk::AllowRequests => !crate::platform::IS_WEB,
            // (there, a file is all there is)
            Risk::PlainKeys => !secrets::file_only_known(),
            _ => true,
        }
    }
}

/// What is allowed, once it was read.
static ALLOWED: Mutex<Option<Vec<Risk>>> = Mutex::new(None);

fn parse(text: &str) -> Vec<Risk> {
    let named = |r: &Risk| text.split(',').any(|w| w.trim() == r.id());
    Risk::ALL.into_iter().filter(named).collect()
}

fn to_text(risks: &[Risk]) -> String {
    let ids: Vec<&str> = risks.iter().map(|r| r.id()).collect();
    ids.join(",")
}

/// What is allowed as far as it is known: nothing until it was read.
fn all() -> Vec<Risk> {
    let allowed = ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
    allowed.clone().unwrap_or_default()
}

/// Reads what is allowed, the first time. Waits for the credential store, so
/// not on the window's thread.
pub(super) fn read() -> Vec<Risk> {
    let known = || ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(risks) = known().as_ref() {
        return risks.clone();
    }
    // (not locked meanwhile: the window looks into it)
    let risks = parse(&secrets::read(ACCOUNT).unwrap_or_default());
    known().get_or_insert(risks).clone()
}

/// Whether the user allowed it, and that was read ([`secrets::look`]).
pub fn allowed(risk: Risk) -> bool {
    all().contains(&risk)
}

fn keep(risk: Risk, on: bool) -> Result<(), String> {
    let mut risks = all();
    risks.retain(|r| *r != risk);
    if on {
        risks.push(risk);
    }
    if risks.is_empty() {
        secrets::delete(ACCOUNT)?;
    } else {
        secrets::write(ACCOUNT, &to_text(&risks), "NotepadEX unsafe agent options")?;
    }
    *ALLOWED.lock().unwrap_or_else(|e| e.into_inner()) = Some(risks);
    Ok(())
}

/// Turns an option on, when `typed` is its phrase.
fn allow(risk: Risk, typed: &str) -> Result<(), String> {
    if !matches(risk, typed) {
        return Err(tr("That is not the text to type.").into_owned());
    }
    if risk == Risk::PlainKeys {
        secrets::to_plain()?;
    }
    keep(risk, true)
}

fn matches(risk: Risk, typed: &str) -> bool {
    typed.trim().eq_ignore_ascii_case(risk.phrase())
}

/// Turns an option off, which needs no words.
fn forbid(risk: Risk) -> Result<(), String> {
    if risk == Risk::PlainKeys {
        secrets::from_plain()?;
    }
    keep(risk, false)
}

/// The window, while it is open.
#[derive(Default)]
pub(super) struct Window {
    /// The option being turned on, and what is typed for it.
    asked: Option<Risk>,
    /// The field for its words gets the keyboard.
    focus: bool,
    typed: String,
    error: Option<String>,
}

/// Opens the window.
pub(super) fn open(a: &mut Agent) {
    a.unsafe_window = Some(Window::default());
}

/// The options that are on, for the panel to say so.
pub(super) fn on() -> Vec<Risk> {
    let mut on = all();
    on.retain(|r| r.applies());
    on
}

/// Every frame: the window.
pub(super) fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.agent.unsafe_window.take() else {
        return;
    };
    let mut open = true;
    crate::os_window::simple(
        ctx,
        "agent-unsafe-options",
        tr(TITLE).into_owned(),
        560.0,
        &mut open,
        |ui| contents(ui, &mut w),
    );
    if open {
        app.agent.unsafe_window = Some(w);
    }
}

fn contents(ui: &mut egui::Ui, w: &mut Window) {
    ui.label(tr("These options are off because they can cost you files, passwords or money. Each one is turned on by typing a sentence, and stays on for this computer until you turn it off.").as_ref());
    if !secrets::look(ui.ctx()) {
        ui.add_space(8.0);
        ui.weak(tr("Waiting for the system keyring…").as_ref());
        return;
    }
    for risk in Risk::ALL.into_iter().filter(|r| r.applies()) {
        ui.add_space(8.0);
        ui.separator();
        let on = allowed(risk);
        ui.horizontal(|ui| {
            let title = tr(risk.title());
            let (word, button) = match on {
                true => ("On", "Turn Off"),
                false => ("Off", "Turn On..."),
            };
            ui.strong(title.as_ref());
            let word = RichText::new(tr(word).as_ref());
            ui.label(match on {
                true => word.strong().color(ui.visuals().error_fg_color),
                false => word.weak(),
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = ui.button(tr(button).as_ref());
                crate::a11y::rename(
                    &button,
                    &format!(
                        "{}: {title}",
                        tr(match on {
                            true => "Turn Off",
                            false => "Turn On",
                        })
                    ),
                );
                if button.clicked() {
                    w.typed.clear();
                    w.error = None;
                    w.asked = None;
                    if on {
                        w.error = forbid(risk).err();
                    } else {
                        w.asked = Some(risk);
                        w.focus = true;
                    }
                }
            });
        });
        ui.label(tr(risk.danger()).as_ref());
        if w.asked == Some(risk) {
            ask(ui, risk, w);
        }
    }
    if let Some(e) = &w.error {
        ui.add_space(8.0);
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
}

/// The field the phrase is typed into.
fn ask(ui: &mut egui::Ui, risk: Risk, w: &mut Window) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(tr("To turn it on, type:").as_ref());
        // (not selectable: it is to be typed)
        ui.add(
            egui::Label::new(RichText::new(risk.phrase()).monospace().strong()).selectable(false),
        );
    });
    ui.horizontal(|ui| {
        let id = ui.scope_id().with(("unsafe_phrase", risk.id()));
        // typed by hand: nothing is pasted here
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Paste(_))));
        }
        let nobody = w.typed.is_empty() && ui.memory(|m| m.focused().is_none());
        let first = std::mem::take(&mut w.focus) || nobody;
        let field = ui.add(
            egui::TextEdit::singleline(&mut w.typed)
                .id(id)
                .desired_width(crate::narrow::field(ui.ctx(), 280.0)),
        );
        crate::a11y::rename(
            &field,
            &format!("{} {}", tr("To turn it on, type:"), risk.phrase()),
        );
        if first {
            field.request_focus();
        }
        let ready = matches(risk, &w.typed);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let button = ui.add_enabled(ready, egui::Button::new(tr("Turn On").as_ref()));
        if button.clicked() || enter && ready {
            w.error = allow(risk, &w.typed).err();
            w.typed.clear();
            w.asked = None;
        } else if ui.button(tr("Cancel").as_ref()).clicked() {
            w.typed.clear();
            w.asked = None;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_phrase_allows() {
        for r in Risk::ALL {
            assert!(matches(r, r.phrase()));
            assert!(matches(r, &format!(" {} ", r.phrase().to_uppercase())));
            for wrong in ["", "yes", "true", r.id(), r.title()] {
                assert!(!matches(r, wrong), "{wrong}");
            }
            let others = Risk::ALL.into_iter().filter(|o| *o != r);
            assert!(others.into_iter().all(|o| !matches(r, o.phrase())));
        }
    }

    #[test]
    fn what_is_kept_is_read_again() {
        assert_eq!(parse(""), []);
        assert_eq!(parse("true"), []);
        assert_eq!(parse(&to_text(&Risk::ALL)), Risk::ALL);
        assert_eq!(parse("overwrite,other"), [Risk::Overwrite]);
    }
}
