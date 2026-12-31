//! Secrets inside ordinary text ([`nex_core::leaks`]), before the text
//! leaves this computer.
//!
//! * For AI models a placeholder stands for each one ([`hide`]). Where a
//!   model writes the text again, its placeholders become the secrets they
//!   stand for ([`reveal`]).
//! * Before a gist, a chat message or a shared document the user is asked
//!   ([`ask`]): in the first two the secrets can be hidden, a document that
//!   is edited together shows them.

use crate::app::App;
use nex_core::leaks::{self, Leak};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::hash::BuildHasher;
use std::ops::Range;
use std::sync::LazyLock;

// ----- for models -----------------------------------------------------------------

const BEGINS: &str = "<HIDDEN_SECRET_";
/// The hexadecimal digits after that, and `>`.
const DIGITS: usize = 8;

/// What stands for `secret`: the same all the time NotepadEX runs, and
/// nothing to guess it from (the hash has a key of its own).
fn placeholder(secret: &str) -> String {
    static KEY: LazyLock<std::hash::RandomState> = LazyLock::new(Default::default);
    format!("{BEGINS}{:08x}>", KEY.hash_one(secret) as u32)
}

/// `text` with placeholders for its secrets.
pub fn hide(text: &str) -> Cow<'_, str> {
    hide_but(text, |_| false)
}

/// The same, without those that `shown` knows.
pub fn hide_but(text: &str, shown: impl Fn(&str) -> bool) -> Cow<'_, str> {
    let mut found = leaks::find(text);
    found.retain(|l| !shown(&text[l.range.clone()]));
    match found.is_empty() {
        true => Cow::Borrowed(text),
        false => Cow::Owned(leaks::replace(text, &found, placeholder)),
    }
}

/// The secrets in `text`.
pub fn secrets(text: &str) -> Vec<String> {
    let found = leaks::find(text);
    found.into_iter().map(|l| text[l.range].into()).collect()
}

/// A text with secrets in it, to be shown in parts.
pub struct Hidden {
    text: String,
    found: Vec<Leak>,
}

impl Hidden {
    /// None when there is nothing to hide.
    pub fn of(text: String) -> Option<Hidden> {
        let found = leaks::find(&text);
        (!found.is_empty()).then_some(Hidden { text, found })
    }

    /// A part of it, in bytes.
    pub fn part(&self, part: Range<usize>) -> String {
        let end = part.end.min(self.text.len());
        leaks::replace_in(
            &self.text,
            &self.found,
            part.start.min(end)..end,
            placeholder,
        )
    }

    pub fn secrets(&self) -> Vec<String> {
        let of = |l: &Leak| self.text[l.range.clone()].to_string();
        self.found.iter().map(of).collect()
    }

    /// Whether byte `at` is in a secret or at its end.
    pub fn is_in_one(&self, at: usize) -> bool {
        self.found
            .iter()
            .any(|l| l.range.start < at && at <= l.range.end)
    }

    /// Whether a part that begins or ends at `at` would cut one.
    pub fn is_cut_at(&self, at: usize) -> bool {
        self.found
            .iter()
            .any(|l| l.range.start < at && at < l.range.end)
    }
}

/// Whether there is a placeholder in `text`.
pub fn has_placeholder(text: &str) -> bool {
    next_placeholder(text).is_some()
}

fn next_placeholder(text: &str) -> Option<Range<usize>> {
    text.match_indices(BEGINS).find_map(|(at, _)| {
        let end = at + BEGINS.len() + DIGITS;
        let digits = text.get(at + BEGINS.len()..end)?;
        let whole = digits.bytes().all(|b| b.is_ascii_hexdigit()) && text[end..].starts_with('>');
        whole.then_some(at..end + 1)
    })
}

/// `text` with the secrets in the place of their placeholders; None when
/// one stands for none of `secrets`.
pub fn reveal(text: &str, secrets: &[String]) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = next_placeholder(rest) {
        let secret = secrets
            .iter()
            .find(|s| placeholder(s) == rest[at.clone()])?;
        out.push_str(&rest[..at.start]);
        out.push_str(secret);
        rest = &rest[at.end..];
    }
    out.push_str(rest);
    Some(out)
}

// ----- for people ------------------------------------------------------------------

/// The secrets in `text`, one a line, for a question about them.
pub fn describe(text: &str) -> Vec<String> {
    describe_some(text, &leaks::find(text))
}

pub fn describe_some(text: &str, found: &[Leak]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let (mut line, mut at) = (1, 0);
    for l in found {
        line += text[at..l.range.start].matches('\n').count();
        at = l.range.start;
        // (a private key is one for each of its lines)
        let key = l.kind == "private key";
        if key && out.last().is_some_and(|o| o.starts_with(l.kind)) {
            continue;
        }
        out.push(format!("{}, line {line}", l.kind));
    }
    out
}

/// The list in a window.
pub fn list_ui(ui: &mut egui::Ui, found: &[String]) {
    for f in found.iter().take(6) {
        ui.add(egui::Label::new(format!("•  {f}")).wrap());
    }
    if found.len() > 6 {
        ui.label(crate::said!("•  and {} more", found.len() - 6));
    }
}

/// What waits for an answer.
pub enum Act {
    Gist {
        name: String,
        text: String,
    },
    Webhook {
        name: String,
        text: String,
    },
    /// Of the window Collaborate and its menu.
    Collab(crate::collab::Waiting),
}

struct Question {
    /// What it is about: a document's name.
    name: String,
    found: Vec<String>,
    act: Act,
}

#[derive(Default)]
pub struct Leaks {
    questions: VecDeque<Question>,
}

/// Asks before `act`, as there are secrets in `name`.
pub fn ask(app: &mut App, name: String, found: Vec<String>, act: Act) {
    let collab = |a: &Act| matches!(a, Act::Collab(_));
    let questions = &app.leaks.questions;
    if collab(&act) && questions.iter().any(|q| collab(&q.act) && q.name == name) {
        // asked already
        return;
    }
    app.leaks.questions.push_back(Question { name, found, act });
}

/// Nobody waits for the answers about a shared session any more.
pub fn session_over(app: &mut App) {
    app.leaks
        .questions
        .retain(|q| !matches!(q.act, Act::Collab(_)));
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Hide,
    AsItIs,
    No,
}

/// Every frame: the question.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(q) = app.leaks.questions.front() else {
        return;
    };
    let id = egui::Id::unique("leaks_question");
    let mut open = !crate::os_window::escaped(ctx, id);
    let mut answer = None;
    let (can_hide, where_to) = match &q.act {
        Act::Gist { .. } => (
            true,
            "It would be in the gist for everybody who has its link.",
        ),
        Act::Webhook { .. } => (true, "Everybody in the chat would see it."),
        Act::Collab(_) => (false, "Everybody in the session would see it."),
    };
    egui::Window::new("Share a password or key?")
        .id(id)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 440.0));
            let text = format!("\"{}\" seems to hold a password or key. {where_to}", q.name);
            ui.add(egui::Label::new(text).wrap());
            ui.add_space(6.0);
            list_ui(ui, &q.found);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if can_hide
                    && ui
                        .button("Hide and Share")
                        .on_hover_text("******** stands in their place")
                        .clicked()
                {
                    answer = Some(Answer::Hide);
                }
                if ui.button("Share Anyway").clicked() {
                    answer = Some(Answer::AsItIs);
                }
                if ui.button("Don't Share").clicked() {
                    answer = Some(Answer::No);
                }
            });
        });
    if answer.is_none() && !open {
        answer = Some(Answer::No);
    }
    let Some(answer) = answer else { return };
    let Some(q) = app.leaks.questions.pop_front() else {
        return;
    };
    let text = |text: String| match answer {
        Answer::Hide => leaks::replace(&text, &leaks::find(&text), |_| "********".into()),
        _ => text,
    };
    match q.act {
        Act::Collab(w) => crate::collab::answered(app, ctx, w, answer != Answer::No),
        _ if answer == Answer::No => {}
        Act::Gist { name, text: t } => crate::integrations::share_gist(app, ctx, name, text(t)),
        Act::Webhook { name, text: t } => {
            crate::integrations::send_webhook(app, ctx, name, text(t))
        }
    }
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_become_the_secrets_again() {
        let text = format!("a\npassword = \"{}\"\nb", "FAKE_SECRET1!");
        let text = text.as_str();
        let hidden = hide(text);
        assert!(!hidden.contains("FAKE_SECRET1") && has_placeholder(&hidden));
        // it is not taken for a secret itself
        assert_eq!(hide(&hidden), hidden);
        assert_eq!(reveal(&hidden, &secrets(text)).as_deref(), Some(text));
        assert_eq!(reveal(&hidden, &[]), None);
        assert_eq!(
            reveal("<HIDDEN_SECRET_", &[]).as_deref(),
            Some("<HIDDEN_SECRET_")
        );
        assert_eq!(hide_but(text, |s| s == "FAKE_SECRET1!"), text);
        assert_eq!(describe(text), ["password, line 2"]);
    }
}
