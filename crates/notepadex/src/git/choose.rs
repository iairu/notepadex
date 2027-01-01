//! What the Git Panel asks for: one of several buttons, one of a list
//! (VS Code's quick pick: a branch, a remote, a stash...), or a text.

use crate::app::App;
use crate::roles::roles;
use egui::{Button, Context, Key, RichText, Ui};
use std::path::Path;
use std::sync::Arc;

type Run = dyn Fn(&mut App, &Context, &Path, &str) + Send + Sync;

/// What is done in a repository with an answer.
#[derive(Clone)]
pub struct Then(Arc<Run>);

impl Then {
    pub fn new(f: impl Fn(&mut App, &Context, &Path, &str) + Send + Sync + 'static) -> Then {
        Then(Arc::new(f))
    }

    pub fn run(&self, app: &mut App, ctx: &Context, root: &Path, answer: &str) {
        (self.0)(app, ctx, root, answer);
    }
}

impl std::fmt::Debug for Then {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("then")
    }
}

impl PartialEq for Then {
    fn eq(&self, other: &Then) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Then {}

/// A question with more answers than one.
#[derive(Debug, Clone)]
pub struct Question {
    pub title: &'static str,
    pub text: String,
    pub warning: Option<String>,
    /// The label, whether work is lost, and what it does. The first is the
    /// usual answer.
    pub choices: Vec<(&'static str, bool, Then)>,
}

/// A row of a [`Pick`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub detail: String,
    /// What the answer is.
    pub value: String,
    /// The heading it is under.
    pub group: &'static str,
}

/// A list to pick from.
#[derive(Debug, Clone)]
pub struct Pick {
    pub title: &'static str,
    pub hint: &'static str,
    pub items: Vec<Item>,
    pub filter: String,
    pub at: usize,
    pub then: Then,
    /// The only one there is, is taken without asking.
    pub skip: bool,
}

impl Pick {
    /// The rows that the filter leaves.
    pub fn shown(&self) -> Vec<usize> {
        let words: Vec<String> = self
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let has = |i: &Item| {
            let text = format!("{} {}", i.label, i.detail).to_lowercase();
            words.iter().all(|w| text.contains(w))
        };
        (0..self.items.len())
            .filter(|i| has(&self.items[*i]))
            .collect()
    }
}

/// What a typed text has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Nothing at all will do as well.
    Any,
    /// Anything but nothing.
    Some,
    /// The name of a branch, a tag or a remote.
    Name,
}

/// A text to type.
#[derive(Debug, Clone)]
pub struct Input {
    pub title: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub text: String,
    pub lines: bool,
    pub button: &'static str,
    pub check: Check,
    pub then: Then,
}

impl Input {
    pub fn ready(&self) -> bool {
        match self.check {
            Check::Any => true,
            Check::Some => !self.text.trim().is_empty(),
            Check::Name => super::branches::valid_name(&as_name(&self.text)),
        }
    }

    pub fn answer(&self) -> String {
        match self.check {
            Check::Any | Check::Some => self.text.trim().to_string(),
            Check::Name => as_name(&self.text),
        }
    }
}

/// A name as typed, with `-` for the spaces in it, as VS Code has it.
pub fn as_name(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join("-")
}

/// What was answered: what to do, and with what.
pub type Answer = Option<(Then, String)>;

/// `Some(None)` is Cancel.
pub fn question_ui(ui: &mut Ui, q: &Question) -> Option<Answer> {
    let mut answer = None;
    ui.add(egui::Label::new(&q.text).wrap());
    if let Some(w) = &q.warning {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(format!("⚠ {w}")).color(roles().bad)).wrap());
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        for (i, (label, danger, then)) in q.choices.iter().enumerate() {
            let button = if *danger {
                Button::new(RichText::new(*label).color(roles().on_danger)).fill(roles().danger)
            } else if i == 0 {
                crate::dialog::primary_button(ui.visuals(), label)
            } else {
                Button::new(*label)
            };
            if ui.add(button).clicked() {
                answer = Some(Some((then.clone(), String::new())));
            }
        }
        if ui.button("Cancel").clicked() {
            answer = Some(None);
        }
    });
    answer
}

pub fn pick_ui(ui: &mut Ui, p: &mut Pick, fresh: bool) -> Option<Answer> {
    let mut answer = None;
    // the list follows the keys while the text has them
    let (up, down, enter) = ui.input_mut(|i| {
        let none = egui::Modifiers::NONE;
        (
            i.consume_key(none, Key::ArrowUp),
            i.consume_key(none, Key::ArrowDown),
            i.key_pressed(Key::Enter),
        )
    });
    let field = ui.add(
        egui::TextEdit::singleline(&mut p.filter)
            .hint_text(p.hint)
            .desired_width(f32::INFINITY),
    );
    if fresh {
        field.request_focus();
    }
    if field.changed() {
        p.at = 0;
    }
    let shown = p.shown();
    let last = shown.len().saturating_sub(1);
    let moved = up || down;
    if down {
        p.at = if p.at >= last { 0 } else { p.at + 1 };
    } else if up {
        p.at = if p.at == 0 { last } else { p.at - 1 };
    }
    p.at = p.at.min(last);
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .id_salt("git_pick")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut group = "";
            for (row, &i) in shown.iter().enumerate() {
                let item = &p.items[i];
                if item.group != group {
                    group = item.group;
                    ui.label(RichText::new(group).small().weak());
                }
                let mut text = egui::text::LayoutJob::default();
                let body = egui::TextStyle::Body.resolve(ui.style());
                let small = egui::TextStyle::Small.resolve(ui.style());
                let (strong, weak) = (ui.visuals().text_color(), ui.visuals().weak_text_color());
                text.append(&item.label, 0.0, egui::TextFormat::simple(body, strong));
                if !item.detail.is_empty() {
                    text.append(&item.detail, 10.0, egui::TextFormat::simple(small, weak));
                }
                let width = ui.available_width();
                let button = Button::selectable(row == p.at, text).truncate();
                let resp = ui
                    .add(button.min_size(egui::vec2(width, 0.0)))
                    .on_hover_text(format!("{}\n{}", item.label, item.detail));
                if moved && row == p.at {
                    resp.scroll_to_me(None);
                }
                if resp.clicked() {
                    answer = Some(Some((p.then.clone(), item.value.clone())));
                }
            }
            if shown.is_empty() {
                ui.weak("Nothing found");
            }
        });
    if enter && answer.is_none() {
        if let Some(&i) = shown.get(p.at) {
            answer = Some(Some((p.then.clone(), p.items[i].value.clone())));
        }
    }
    answer
}

pub fn input_ui(ui: &mut Ui, t: &mut Input, fresh: bool) -> Option<Answer> {
    let mut answer = None;
    let id = ui.add(egui::Label::new(t.label).wrap()).id;
    let edit = if t.lines {
        egui::TextEdit::multiline(&mut t.text).desired_rows(6)
    } else {
        egui::TextEdit::singleline(&mut t.text)
    };
    let field = ui
        .add(edit.hint_text(t.hint).desired_width(f32::INFINITY))
        .labelled_by(id);
    if fresh {
        field.request_focus();
    }
    let ready = t.ready();
    if t.check == Check::Name && !t.text.trim().is_empty() {
        let name = t.answer();
        if !ready {
            ui.label(RichText::new("Not a valid name").small().color(roles().bad));
        } else if name != t.text.trim() {
            ui.label(
                RichText::new(crate::said!("It will be called {name}"))
                    .small()
                    .weak(),
            );
        }
    }
    let enter = if t.lines {
        ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter))
    } else {
        field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    };
    ui.add_space(10.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 24.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if ui.button("Cancel").clicked() {
                answer = Some(None);
            }
            let ok = ui.add_enabled(ready, crate::dialog::primary_button(ui.visuals(), t.button));
            if ok.clicked() || (enter && ready) {
                answer = Some(Some((t.then.clone(), t.answer())));
            }
        },
    );
    answer
}

/// What a list is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Branches, remote branches and tags, each if asked for.
    Refs {
        local: bool,
        remote: bool,
        tags: bool,
        /// The branch checked out as well.
        current: bool,
    },
    Remotes,
    /// The remotes, to ask only if there are several.
    Remote,
    Stashes,
    /// The tags the remote has.
    RemoteTags,
    /// The other worktrees: their paths, here (`local`) or as git has them.
    Worktrees {
        local: bool,
    },
}

impl Source {
    pub const BRANCHES: Source = Source::Refs {
        local: true,
        remote: false,
        tags: false,
        current: false,
    };
    pub const EVERYTHING: Source = Source::Refs {
        local: true,
        remote: true,
        tags: true,
        current: true,
    };
}

#[cfg(not(target_arch = "wasm32"))]
pub use load::{load, remotes};

#[cfg(not(target_arch = "wasm32"))]
mod load {
    use super::super::{branches, git, ops, permalink, stash};
    use super::{Item, Source};
    use std::path::Path;

    /// The remotes, the one the branch is tracking first.
    pub fn remotes(root: &Path) -> Result<Vec<String>, String> {
        let mut list: Vec<String> = git(root, &["remote"])?
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        let upstream = ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"];
        let upstream = git(root, &upstream).ok().map(|u| u.trim().to_string());
        let first = permalink::pick_remote(upstream.as_deref(), &list).map(String::from);
        list.sort_by_key(|r| Some(r) != first.as_ref());
        Ok(list)
    }

    pub fn load(root: &Path, source: Source, by_name: bool) -> Result<Vec<Item>, String> {
        let mut out = Vec::new();
        match source {
            Source::Refs {
                local,
                remote,
                tags,
                current,
            } => {
                let sort = if by_name {
                    "--sort=refname"
                } else {
                    "--sort=-committerdate"
                };
                let args = [
                    "for-each-ref",
                    sort,
                    branches::FORMAT,
                    "refs/heads",
                    "refs/remotes",
                ];
                let mut list = branches::parse(&git(root, &args)?);
                list.sort_by_key(|b| b.remote);
                for b in list {
                    let wanted = if b.remote { remote } else { local };
                    if wanted && (current || !b.head) {
                        out.push(Item {
                            detail: format!("{} · {}", b.when, b.subject),
                            value: if b.remote {
                                format!("refs/remotes/{}", b.name)
                            } else {
                                b.name.clone()
                            },
                            label: b.name,
                            group: if b.remote {
                                "Remote branches"
                            } else {
                                "Branches"
                            },
                        });
                    }
                }
                if tags {
                    out.extend(ops::tags(root).into_iter().map(|t| Item {
                        detail: format!("{} · {}", t.when, t.subject),
                        value: format!("refs/tags/{}", t.name),
                        label: t.name,
                        group: "Tags",
                    }));
                }
            }
            Source::Remotes | Source::Remote => {
                for r in remotes(root)? {
                    let url = git(root, &["remote", "get-url", &r]).unwrap_or_default();
                    out.push(Item {
                        detail: super::super::scm_log::without_secrets(url.trim()),
                        value: r.clone(),
                        label: r,
                        group: "",
                    });
                }
            }
            Source::Stashes => {
                let list = git(root, &["stash", "list", stash::FORMAT])?;
                out.extend(stash::parse(&list).into_iter().map(|s| Item {
                    label: s.short_message().to_string(),
                    detail: match s.branch() {
                        Some(b) => format!("{} · {b} · {}", s.name, s.when),
                        None => format!("{} · {}", s.name, s.when),
                    },
                    value: s.name,
                    group: "",
                }));
            }
            Source::RemoteTags => {
                let first = remotes(root)?.into_iter().next();
                let remote = first.ok_or("The repository has no remote")?;
                let list = git(root, &["ls-remote", "--tags", "--refs", &remote])?;
                for line in list.lines() {
                    let Some((oid, name)) = line.split_once("\trefs/tags/") else {
                        continue;
                    };
                    out.push(Item {
                        label: name.to_string(),
                        detail: format!("{remote} · {}", &oid[..oid.len().min(8)]),
                        value: format!("{remote}\n{name}"),
                        group: "",
                    });
                }
            }
            Source::Worktrees { local } => {
                out.extend(ops::worktrees(root).into_iter().skip(1).map(|w| Item {
                    label: w.name().to_string(),
                    detail: format!("{} · {}", w.branch.clone().unwrap_or_default(), w.path),
                    value: if local {
                        w.local.display().to_string()
                    } else {
                        w.path
                    },
                    group: "",
                }));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_and_names() {
        let item = |label: &str, detail: &str| Item {
            label: label.into(),
            detail: detail.into(),
            ..Item::default()
        };
        let mut p = Pick {
            title: "",
            hint: "",
            items: vec![item("main", "2 days ago"), item("feature/git", "Start")],
            filter: "GIT start".into(),
            at: 0,
            then: Then::new(|_, _, _, _| {}),
            skip: false,
        };
        assert_eq!(p.shown(), [1]);
        p.filter.clear();
        assert_eq!(p.shown(), [0, 1]);
        assert_eq!(as_name(" my new  branch "), "my-new-branch");
    }
}
