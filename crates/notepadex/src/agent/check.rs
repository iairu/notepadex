//! Whether the model or agent picked in the panel can be used: looked at
//! when it is picked, without holding up the window, and said at the end
//! of the thread when it cannot. A message sent to it says so too, with
//! the error it fails with.

use super::providers::{self, Provider};
use super::{acp, Action, Agent, ModelsFound};
use crate::app::App;
use crate::motion::UiExt as _;
use egui::{RichText, Ui};
use std::sync::mpsc::Receiver;

/// What is picked.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Picked {
    Model(Provider, String),
    Agent(String),
}

#[derive(Debug)]
enum State {
    /// The provider is asked.
    Asking(Receiver<Result<(), String>>),
    /// The agent starts, and opens a session.
    Starting,
    Failed(String),
}

/// The last thing picked, until it is known to work.
#[derive(Debug)]
pub(super) struct Check {
    of: Picked,
    state: State,
}

impl Agent {
    pub(super) fn picked(&self) -> Picked {
        if self.settings.external.is_empty() {
            Picked::Model(self.settings.provider, self.settings.model.clone())
        } else {
            Picked::Agent(self.settings.external.clone())
        }
    }

    /// The check of what is picked now.
    fn check_now(&self) -> Option<&Check> {
        self.check.as_ref().filter(|c| c.of == self.picked())
    }

    /// Why what is picked cannot be used, when that is known.
    pub(super) fn trouble(&self) -> Option<&str> {
        match &self.check_now()?.state {
            State::Failed(why) => Some(why),
            _ => None,
        }
    }

    /// Agent `id` is being checked.
    pub(super) fn checking(&self, id: &str) -> bool {
        self.check.as_ref().is_some_and(|c| {
            matches!(&c.of, Picked::Agent(a) if a == id) && matches!(c.state, State::Starting)
        })
    }

    /// Says that agent `id` is being installed, while it is.
    pub(super) fn installing(&self, id: &str) -> Option<String> {
        let conn = self.connections.get(id)?;
        let text = || crate::native_lang::ui("Installing {} agent…");
        conn.installing()
            .then(|| text().replacen("{}", &conn.spec.name, 1))
    }

    /// Says that what is picked cannot be used.
    pub(super) fn say_trouble(&mut self, why: String) {
        self.check = Some(Check {
            of: self.picked(),
            state: State::Failed(why),
        });
    }

    /// What came of the check of agent `id`, if it is being checked.
    pub(super) fn checked(&mut self, id: &str, result: Result<(), String>) {
        if self.checking(id) {
            self.check = result.err().map(|why| Check {
                of: Picked::Agent(id.to_string()),
                state: State::Failed(why),
            });
        }
    }

    /// A provider's models were listed, or could not be: says so when the
    /// model picked is one of its own.
    pub(super) fn listed(&mut self, (p, found): &ModelsFound) {
        let model = &self.settings.model;
        if model.is_empty() || self.picked() != Picked::Model(*p, model.clone()) {
            return;
        }
        match found {
            Err(why) => self.say_trouble(why.clone()),
            Ok(models) => match providers::among(*p, models, model) {
                Ok(()) if self.trouble().is_some() => self.check = None,
                // (a hosted provider has models that it does not list, or
                // that are left out of the list)
                Err(why) if *p == Provider::Ollama => self.say_trouble(why),
                _ => {}
            },
        }
    }
}

/// Looks whether what was just picked can be used.
pub(super) fn start(app: &mut App, ctx: &egui::Context) {
    let of = app.agent.picked();
    let state = match &of {
        Picked::Model(_, name) if name.is_empty() => {
            app.agent.check = None;
            return;
        }
        Picked::Model(p, name) => {
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = ctx.clone();
            let url = app.agent.settings.base_url();
            providers::check_model(*p, url, name.clone(), move |r| {
                let _ = tx.send(r);
                wake.request_repaint();
            });
            State::Asking(rx)
        }
        Picked::Agent(_) => State::Starting,
    };
    let agent = matches!(state, State::Starting);
    app.agent.check = Some(Check { of, state });
    if agent {
        acp::look(app, ctx);
    }
}

/// Every frame: what the provider said.
pub(super) fn frame(a: &mut Agent) {
    let Some(c) = &mut a.check else {
        return;
    };
    let State::Asking(rx) = &c.state else {
        return;
    };
    match rx.try_recv() {
        Ok(Err(why)) => c.state = State::Failed(why),
        Err(std::sync::mpsc::TryRecvError::Empty) => {}
        _ => a.check = None,
    }
}

/// At the end of the thread and in Inline Assist: what is being looked at, or what is wrong.
pub(super) fn ui(ui: &mut Ui, a: &Agent, t: &crate::theme::Theme, actions: &mut Vec<Action>) {
    let Some(c) = a.check_now() else {
        return;
    };
    let State::Failed(why) = &c.state else {
        ui.horizontal(|ui| {
            ui.busy();
            let text = a.installing(&a.settings.external).unwrap_or_else(|| {
                crate::native_lang::ui("Checking {}…").replacen("{}", &a.panel_label(), 1)
            });
            ui.label(RichText::new(text).color(t.dim_text));
        });
        return;
    };
    super::error_box(ui, t, |ui| {
        let title =
            crate::native_lang::ui("{} cannot be used now.").replacen("{}", &a.panel_label(), 1);
        ui.label(RichText::new(title).strong().color(t.error));
        ui.add(egui::Label::new(RichText::new(why).color(t.error)).wrap());
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(crate::native_lang::ui("Check Again").as_ref())
                .clicked()
            {
                if matches!(c.of, Picked::Model(..)) {
                    actions.push(Action::Refresh);
                }
                actions.push(Action::Check);
            }
            if matches!(c.of, Picked::Model(Provider::Ollama, _)) {
                ui.hyperlink_to(
                    crate::native_lang::ui("Download Ollama").as_ref(),
                    "https://ollama.com/download",
                );
            }
        });
    });
    ui.add_space(6.0);
}
