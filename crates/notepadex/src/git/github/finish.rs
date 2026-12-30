//! What ends a pull request or an issue: merging, marking a draft ready,
//! closing and reopening, and its labels.

use super::model::{Label, Way};
use super::*;
use crate::motion::UiExt as _;
use crate::roles::roles;
use egui::{RichText, Ui};
use serde_json::json;
use std::collections::BTreeSet;

/// The merge being prepared.
pub struct Merging {
    key: Key,
    way: Way,
    /// Empty: what the server writes itself.
    message: String,
    delete_branch: bool,
}

/// The labels being picked.
pub struct Labelling {
    key: Key,
    filter: String,
    /// Those it had when the picking began, and those it is to have.
    had: BTreeSet<String>,
    picked: BTreeSet<String>,
}

impl Labelling {
    /// The labels to add and to remove: only what was changed here, so
    /// that what others changed meanwhile stays.
    fn changes(&self) -> (Vec<String>, Vec<String>) {
        (
            self.picked.difference(&self.had).cloned().collect(),
            self.had.difference(&self.picked).cloned().collect(),
        )
    }
}

/// What a button asked for.
enum Act {
    Merge,
    Ready,
    Open(bool, Option<&'static str>),
    Labels,
}

impl GitHub {
    /// The buttons under the title, and what they open.
    pub(super) fn finish_ui(
        &mut self,
        app: &App,
        ui: &mut Ui,
        key: &Key,
        item: &Item,
        pull: Option<&Pull>,
    ) {
        if self.login(&key.0.host).is_none() {
            return;
        }
        // until it is known what the user may do, nothing is offered
        let Some(info) = self.infos.get(&key.0).and_then(Slot::ok).cloned() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let forge = key.0.forge();
        let own = self.me(&key.0.host).eq_ignore_ascii_case(&item.author);
        let may_merge = pull.is_some_and(|p| p.can_merge.unwrap_or(info.push));
        let may_change = own || info.triage;
        let what = if item.pull {
            forge.pull_title()
        } else {
            "Issue"
        };
        let busy = self.running(&sending(key));
        let mut act = None;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                match item.state {
                    State::Draft if may_change => {
                        if ui
                            .button("Ready for Review")
                            .on_hover_text(format!(
                                "It is a draft: say that it can be reviewed and merged (this {} cannot be merged before)",
                                forge.pull()
                            ))
                            .clicked()
                        {
                            act = Some(Act::Ready);
                        }
                    }
                    State::Open if may_merge => {
                        let conflicts = pull.is_some_and(|p| p.ready == Ready::Conflicts);
                        let open = self.merging.as_ref().is_some_and(|m| m.key == *key);
                        if ui
                            .add_enabled(!conflicts, egui::Button::new("Merge...").selected(open))
                            .on_disabled_hover_text(
                                "It conflicts with the base branch. Check it out, merge the base branch into it, and push.",
                            )
                            .clicked()
                        {
                            if open {
                                self.merging = None;
                            } else {
                                self.prepare_merge(key, pull, &info);
                            }
                        }
                    }
                    _ => {}
                }
                if may_change {
                    match item.state {
                        State::Open | State::Draft => {
                            if ui.button(crate::said!("Close {what}")).clicked() {
                                act = Some(Act::Open(false, Some("completed")));
                            }
                            if !item.pull
                                && forge == Forge::GitHub
                                && ui
                                    .button("Close as Not Planned")
                                    .on_hover_text("Close it as something that will not be done")
                                    .clicked()
                            {
                                act = Some(Act::Open(false, Some("not_planned")));
                            }
                        }
                        State::Closed => {
                            if ui.button(crate::said!("Reopen {what}")).clicked() {
                                act = Some(Act::Open(true, None));
                            }
                        }
                        State::Merged => {}
                    }
                }
                if info.triage {
                    let open = self.labelling.as_ref().is_some_and(|l| l.key == *key);
                    if ui
                        .add(egui::Button::new("Labels...").selected(open))
                        .clicked()
                    {
                        if open {
                            self.labelling = None;
                        } else {
                            let had: BTreeSet<String> =
                                item.labels.iter().map(|l| l.name.clone()).collect();
                            self.labelling = Some(Labelling {
                                key: key.clone(),
                                filter: String::new(),
                                picked: had.clone(),
                                had,
                            });
                        }
                    }
                }
            });
            if busy {
                ui.busy();
            }
        });
        if let (State::Open, Some(p)) = (item.state, pull) {
            if self.merge_ui(ui, key, p, &info, busy) {
                act = Some(Act::Merge);
            }
        }
        if self.labels_ui(app, ui, key, busy) {
            act = Some(Act::Labels);
        }
        let Some(act) = act else {
            return;
        };
        self.error = None;
        match act {
            Act::Merge => {
                if let Some(p) = pull {
                    self.merge(&ctx, key, p, &info);
                }
            }
            Act::Ready => self.mark_ready(&ctx, key, pull),
            Act::Open(open, reason) => self.set_open(&ctx, key, open, reason),
            Act::Labels => self.save_labels(&ctx, key),
        }
    }

    fn prepare_merge(&mut self, key: &Key, pull: Option<&Pull>, info: &Info) {
        let Some(&first) = info.ways.first() else {
            return;
        };
        let wanted = match pull.and_then(|p| p.squash) {
            Some(true) => Some(Way::Squash),
            Some(false) => Some(Way::Merge),
            None => self.way,
        };
        self.merging = Some(Merging {
            key: key.clone(),
            way: wanted.filter(|w| info.ways.contains(w)).unwrap_or(first),
            message: String::new(),
            delete_branch: pull.and_then(|p| p.delete_branch).unwrap_or(false),
        });
    }

    /// How to merge, and the button that does it; `true` when clicked.
    fn merge_ui(&mut self, ui: &mut Ui, key: &Key, p: &Pull, info: &Info, busy: bool) -> bool {
        let Some(m) = self.merging.as_mut().filter(|m| m.key == *key) else {
            return false;
        };
        let forge = key.0.forge();
        let (mut go, mut cancel) = (false, false);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if info.ways.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    for w in &info.ways {
                        ui.radio_value(&mut m.way, *w, w.label())
                            .on_hover_text(w.tip(forge));
                    }
                });
            }
            // the commits keep their own messages
            if m.way != Way::Rebase {
                ui.add(
                    egui::TextEdit::multiline(&mut m.message)
                        .hint_text(format!(
                            "Commit message (empty: the one {} writes)",
                            forge.name()
                        ))
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
            }
            if deletable(key, p, info) {
                ui.checkbox(
                    &mut m.delete_branch,
                    format!("Delete branch {} afterwards", p.head_ref),
                );
            } else if info.deletes_branches {
                ui.label(
                    RichText::new(format!(
                        "{} deletes the branch afterwards, as the repository is set.",
                        forge.name()
                    ))
                    .small()
                    .weak(),
                );
            }
            let note = match p.ready {
                Ready::Conflicts => Some(("It conflicts with the base branch.", roles().bad)),
                Ready::Unstable => Some(("Some checks failed or are not done.", roles().warn)),
                Ready::Behind => Some(("The base branch has newer commits.", roles().warn)),
                Ready::Blocked(why) => Some((why, roles().warn)),
                _ => None,
            };
            if let Some((text, colour)) = note {
                ui.label(RichText::new(text).small().color(colour));
            }
            ui.horizontal_wrapped(|ui| {
                let ok = !busy && p.ready != Ready::Conflicts;
                let label = crate::said!("{} into {}", m.way.label(), p.base_ref);
                go = ui
                    .add_enabled(ok, egui::Button::new(label))
                    .on_hover_text(
                        "Merges the commits shown here. It stops when new ones were pushed since.",
                    )
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.merging = None;
        }
        go
    }

    /// The labels to pick from; `true` when they are to be saved.
    fn labels_ui(&mut self, app: &App, ui: &mut Ui, key: &Key, busy: bool) -> bool {
        if self.labelling.as_ref().is_none_or(|l| l.key != *key) {
            return false;
        }
        let ctx = ui.ctx().clone();
        self.ask_labels(&ctx, &key.0);
        let Some(l) = &mut self.labelling else {
            return false;
        };
        let all = self.labels.get(&key.0).and_then(|s| s.value.as_ref());
        let (mut save, mut cancel) = (false, false);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match all {
                None => {
                    ui.busy();
                }
                Some(Err(e)) => {
                    ui.add(egui::Label::new(RichText::new(e).color(app.theme.error)).wrap());
                }
                Some(Ok(all)) if all.is_empty() => {
                    ui.label("The repository has no labels.");
                }
                Some(Ok(all)) => {
                    ui.add(
                        egui::TextEdit::singleline(&mut l.filter)
                            .hint_text("Find a label")
                            .desired_width(f32::INFINITY),
                    );
                    let find = l.filter.trim().to_lowercase();
                    egui::ScrollArea::vertical()
                        .id_salt("github_labels")
                        .max_height(180.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for label in all {
                                if label.name.to_lowercase().contains(&find) {
                                    label_row(ui, label, &mut l.picked);
                                }
                            }
                        });
                }
            }
            ui.horizontal(|ui| {
                let changed = l.picked != l.had;
                save = ui
                    .add_enabled(changed && !busy, egui::Button::new("Save Labels"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.labelling = None;
        }
        save
    }

    fn ask_labels(&mut self, ctx: &egui::Context, repo: &Repo) {
        let slot = self.labels.entry(repo.clone()).or_default();
        if !std::mem::take(&mut slot.want) {
            return;
        }
        let (r, to) = (repo.clone(), repo.clone());
        self.ask(
            ctx,
            format!("labels {}", repo.web()),
            &repo.host,
            move |c| match r.forge() {
                Forge::GitLab => gitlab::labels(c, &r),
                Forge::GitHub => Ok(c
                    .all(&api::path(&r, "labels"), None, 10)?
                    .iter()
                    .map(model::label)
                    .collect()),
            },
            move |app, _, r| app.git.github.labels.entry(to).or_default().set(r),
        );
    }

    /// Sends a change, then reads the pull request or issue again. `work`
    /// says what is to be told although it went well.
    fn change(
        &mut self,
        ctx: &egui::Context,
        key: &Key,
        done: String,
        work: impl FnOnce(&Client) -> Result<Option<String>, String> + Send + 'static,
    ) {
        let to = key.clone();
        self.ask(ctx, sending(key), &key.0.host, work, move |app, ctx, r| {
            let gh = &mut app.git.github;
            match r {
                Ok(warning) => {
                    gh.error = warning;
                    if gh.merging.as_ref().is_some_and(|m| m.key == to) {
                        gh.merging = None;
                    }
                    if gh.labelling.as_ref().is_some_and(|l| l.key == to) {
                        gh.labelling = None;
                    }
                    gh.lists.retain(|(r, _), _| *r != to.0);
                    gh.detail(to).refresh();
                    app.notify(ctx, done);
                }
                Err(e) => {
                    gh.error = Some(e);
                    // it may have been changed by someone else
                    gh.detail(to).main.want = true;
                }
            }
        });
    }

    fn merge(&mut self, ctx: &egui::Context, key: &Key, p: &Pull, info: &Info) {
        let Some(m) = self.merging.as_ref().filter(|m| m.key == *key) else {
            return;
        };
        let (way, message) = (m.way, m.message.clone());
        let deletable = deletable(key, p, info);
        let delete = m.delete_branch && deletable;
        self.way = Some(way);
        let (repo, n, _) = key.clone();
        let (sha, branch) = (p.head_sha.clone(), p.head_ref.clone());
        let done = crate::said!("{} merged into {}", named(key), p.base_ref);
        self.change(ctx, key, done, move |c| match repo.forge() {
            Forge::GitLab => gitlab::merge(c, &repo, n, way, &sha, &message, delete).map(|()| None),
            Forge::GitHub => merge_on_github(c, &repo, n, way, &sha, &message, delete, &branch),
        });
    }

    fn mark_ready(&mut self, ctx: &egui::Context, key: &Key, pull: Option<&Pull>) {
        let (repo, n, _) = key.clone();
        let node = pull.map(|p| p.node.clone()).unwrap_or_default();
        let done = format!("{} is ready for review", named(key));
        self.change(ctx, key, done, move |c| {
            match repo.forge() {
                Forge::GitLab => gitlab::mark_ready(c, &repo, n)?,
                // the REST API cannot do it
                Forge::GitHub => {
                    c.graphql(
                        "mutation($id: ID!) { markPullRequestReadyForReview(input: {pullRequestId: $id}) { clientMutationId } }",
                        &json!({ "id": node }),
                    )?;
                }
            }
            Ok(None)
        });
    }

    fn set_open(
        &mut self,
        ctx: &egui::Context,
        key: &Key,
        open: bool,
        reason: Option<&'static str>,
    ) {
        let (repo, n, kind) = key.clone();
        let done = format!(
            "{} {}",
            named(key),
            if open { "reopened" } else { "closed" }
        );
        self.change(ctx, key, done, move |c| {
            match (repo.forge(), kind) {
                (Forge::GitLab, _) => gitlab::set_open(c, &repo, kind, n, open)?,
                (Forge::GitHub, _) => {
                    let (list, body) = state_on_github(kind, open, reason);
                    c.send("PATCH", &api::path(&repo, &format!("{list}/{n}")), &body)?;
                }
            }
            Ok(None)
        });
    }

    fn save_labels(&mut self, ctx: &egui::Context, key: &Key) {
        let Some(l) = &self.labelling else {
            return;
        };
        let (add, remove) = l.changes();
        let (repo, n, kind) = key.clone();
        let done = crate::said!("{}: labels saved", named(key));
        self.change(ctx, key, done, move |c| {
            if repo.forge() == Forge::GitLab {
                gitlab::change_labels(c, &repo, kind, n, &add, &remove)?;
                return Ok(None);
            }
            // a pull request's labels are its issue's
            let at = api::path(&repo, &format!("issues/{n}/labels"));
            if !add.is_empty() {
                c.post(&at, &json!({ "labels": add }))?;
            }
            for name in &remove {
                c.delete(&format!("{at}/{}", api::encode(name)))?;
            }
            Ok(None)
        });
    }
}

/// "GitHub: pull request #5".
fn named(key: &Key) -> String {
    let forge = key.0.forge();
    let pull = key.2 == Kind::Pulls;
    let what = if pull { forge.pull() } else { "issue" };
    format!("{}: {what} {}{}", forge.name(), forge.sign(pull), key.1)
}

/// Whether the user is asked if the branch is to be deleted: it is in the
/// repository itself, not its main one, and not deleted anyway.
fn deletable(key: &Key, p: &Pull, info: &Info) -> bool {
    !info.deletes_branches
        && p.head_ref != info.default_branch
        && p.head_repo
            .as_deref()
            .is_some_and(|h| h.eq_ignore_ascii_case(&key.0.full_name()))
}

/// Where GitHub changes a state, and how.
fn state_on_github(
    kind: Kind,
    open: bool,
    reason: Option<&'static str>,
) -> (&'static str, serde_json::Value) {
    let mut body = json!({ "state": if open { "open" } else { "closed" } });
    match kind {
        Kind::Pulls => ("pulls", body),
        Kind::Issues => {
            if let Some(r) = reason {
                body["state_reason"] = r.into();
            }
            ("issues", body)
        }
    }
}

/// Merges, then deletes the branch if asked to. That it was not deleted is
/// told, but the merge is done.
#[allow(clippy::too_many_arguments)]
fn merge_on_github(
    c: &Client,
    repo: &Repo,
    n: u64,
    way: Way,
    sha: &str,
    message: &str,
    delete: bool,
    branch: &str,
) -> Result<Option<String>, String> {
    let mut body = json!({ "merge_method": way.api(), "sha": sha });
    if way != Way::Rebase && !message.trim().is_empty() {
        // the first line is the commit's title
        let (title, rest) = message
            .trim()
            .split_once('\n')
            .unwrap_or((message.trim(), ""));
        body["commit_title"] = title.trim().into();
        body["commit_message"] = rest.trim().into();
    }
    c.send("PUT", &api::path(repo, &format!("pulls/{n}/merge")), &body)?;
    if !delete {
        return Ok(None);
    }
    let name: Vec<String> = branch.split('/').map(api::encode).collect();
    let at = api::path(repo, &format!("git/refs/heads/{}", name.join("/")));
    Ok(c.delete(&at)
        .err()
        .map(|e| format!("It was merged, but branch {branch} was not deleted:\n{e}")))
}

fn label_row(ui: &mut Ui, l: &Label, picked: &mut BTreeSet<String>) {
    ui.horizontal(|ui| {
        let mut on = picked.contains(&l.name);
        let [r, g, b] = l.colour;
        let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        ui.painter()
            .circle_filled(dot.center(), 4.5, egui::Color32::from_rgb(r, g, b));
        if ui.checkbox(&mut on, &l.name).changed() {
            if on {
                picked.insert(l.name.clone());
            } else {
                picked.remove(&l.name);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::api::tests::server;
    use super::*;

    fn key(host: &str, kind: Kind) -> Key {
        (Repo::from_full_name(host, "a/b").unwrap(), 5, kind)
    }

    #[test]
    fn a_merge_and_its_branch() {
        let (base, asked) = server(vec![
            (200, r#"{"merged": true}"#.into()),
            (422, r#"{"message": "Reference does not exist"}"#.into()),
        ]);
        let c = Client::at(Forge::GitHub, base, Some("t".into()));
        let repo = key("github.com", Kind::Pulls).0;
        let message = "Title\n\nWhy";
        let r = merge_on_github(&c, &repo, 5, Way::Squash, "abc", message, true, "feat/a#b");
        // merged all the same
        assert!(r.unwrap().unwrap().contains("feat/a#b was not deleted"));
        let asked = asked.lock().unwrap();
        assert!(asked[0].0.starts_with("PUT /repos/a/b/pulls/5/merge "));
        let sent: serde_json::Value = serde_json::from_str(&asked[0].2).unwrap();
        assert_eq!(
            sent,
            json!({"merge_method": "squash", "sha": "abc",
                "commit_title": "Title", "commit_message": "Why"})
        );
        assert!(asked[1]
            .0
            .starts_with("DELETE /repos/a/b/git/refs/heads/feat/a%23b "));
    }

    #[test]
    fn which_branches_are_offered_for_deletion() {
        let k = key("github.com", Kind::Pulls);
        let info = Info {
            default_branch: "main".into(),
            ..Info::default()
        };
        let mut p = Pull {
            head_ref: "x".into(),
            head_repo: Some("A/b".into()),
            ..Pull::default()
        };
        assert!(deletable(&k, &p, &info));
        p.head_ref = "main".into();
        assert!(!deletable(&k, &p, &info));
        p.head_ref = "x".into();
        p.head_repo = Some("fork/b".into());
        assert!(!deletable(&k, &p, &info));
    }

    #[test]
    fn labels_and_names() {
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        let l = Labelling {
            key: key("github.com", Kind::Issues),
            filter: String::new(),
            had: set(&["a", "b"]),
            picked: set(&["b", "c"]),
        };
        assert_eq!(l.changes(), (vec!["c".into()], vec!["a".into()]));
        assert_eq!(
            named(&key("gitlab.com", Kind::Pulls)),
            "GitLab: merge request !5"
        );
        assert_eq!(named(&key("gitlab.com", Kind::Issues)), "GitLab: issue #5");
        let (list, body) = state_on_github(Kind::Issues, false, Some("not_planned"));
        assert_eq!(list, "issues");
        assert_eq!(body["state_reason"], "not_planned");
    }
}
