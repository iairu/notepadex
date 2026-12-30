//! The pull request panel: the lists, a pull request or issue, and the forms.

use super::model::{Item, Label};
use super::*;
use crate::git::blame::{now, relative_time};
use crate::motion::UiExt as _;
use crate::theme::Theme;
use egui::{Color32, RichText, Ui};

pub const GREEN: Color32 = Color32::from_rgb(0x2E, 0xA0, 0x43);
pub const RED: Color32 = Color32::from_rgb(0xD0, 0x40, 0x40);
const PURPLE: Color32 = Color32::from_rgb(0x9A, 0x5C, 0xE0);
pub const AMBER: Color32 = Color32::from_rgb(0xD0, 0x90, 0x10);

fn state_colour(s: State, t: &Theme) -> Color32 {
    match s {
        State::Open => GREEN,
        State::Draft => t.dim_text,
        State::Merged => PURPLE,
        State::Closed => RED,
    }
}

/// "3 days ago" of a time as the server writes it.
pub fn ago(iso: &str) -> String {
    model::seconds(iso)
        .map(|s| relative_time(s, now()))
        .unwrap_or_default()
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let Some(root) = crate::git::current_root(app) else {
        ui.add_space(6.0);
        ui.label("The active document is not in a git repository.");
        ui.add_space(4.0);
        ui.label("Open a file from a repository, or add its folder in Folder as Workspace.");
        return;
    };
    // the panel's state is lent to the panel while it draws
    let mut gh = std::mem::take(&mut app.git.github);
    gh.show(app, ui, &root);
    app.git.github = gh;
}

impl GitHub {
    fn show(&mut self, app: &mut App, ui: &mut Ui, root: &Path) {
        let ctx = ui.ctx().clone();
        let Some(remotes) = self.remotes.get(root).cloned() else {
            self.ask_remotes(&ctx, root);
            ui.busy();
            return;
        };
        if remotes.is_empty() {
            ui.add_space(6.0);
            ui.label("None of the repository's remotes is on GitHub or GitLab.");
            if ui.button("Look Again").clicked() {
                self.remotes.remove(root);
            }
            return;
        }
        let repo = self
            .chosen
            .get(root)
            .cloned()
            .unwrap_or_else(|| remotes[0].repo.clone());
        if !self.accounts.contains_key(&repo.host) {
            self.ask_account(&ctx, &repo.host);
            ui.busy();
            return;
        }
        self.ask_info(&ctx, &repo);
        self.take_wish(app, &ctx, root, &repo, &remotes);
        self.header_ui(ui, root, &repo, &remotes);
        self.account_ui(app, ui, &repo.host);
        if let Some(e) = self.error.clone() {
            let mut close = false;
            egui::Frame::group(ui.style())
                .fill(app.theme.error.gamma_multiply(0.12))
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        close = ui.small_button("×").on_hover_text("Dismiss").clicked();
                        ui.add(egui::Label::new(e).wrap());
                    });
                });
            if close {
                self.error = None;
            }
        }
        match self.view.clone() {
            View::List => self.list_ui(app, ui, &repo),
            View::Item(kind, n) => self.item_ui(app, ui, root, &(repo, n, kind)),
            View::NewPull => self.new_pull_ui(app, ui, root, &repo, &remotes),
            View::NewIssue => self.new_issue_ui(app, ui, &repo),
        }
    }

    /// Does what a command asked for, now that the repository is known.
    fn take_wish(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        root: &Path,
        repo: &Repo,
        remotes: &[local::Remote],
    ) {
        match self.wish {
            None => {}
            Some(Wish::NewPull) => {
                self.wish = None;
                self.view = View::NewPull;
            }
            Some(Wish::OfBranch) => {
                let Some(status) = app.git.repos.get(root) else {
                    return; // git is still being asked
                };
                self.wish = None;
                if status.branch == "(detached)" {
                    app.notify(
                        ctx,
                        format!("{}: no branch is checked out", repo.forge().name()),
                    );
                    return;
                }
                let branch = status.branch.clone();
                let from = push_remote(app, root, remotes).repo;
                self.find_of_branch(ctx, repo, &from, &branch);
            }
        }
    }

    fn header_ui(&mut self, ui: &mut Ui, root: &Path, repo: &Repo, remotes: &[local::Remote]) {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            // the repositories of the remotes, and those they are forks of
            let mut choices: Vec<Repo> = Vec::new();
            let parents = remotes
                .iter()
                .filter_map(|r| self.infos.get(&r.repo)?.ok()?.parent.clone());
            for r in remotes.iter().map(|r| r.repo.clone()).chain(parents) {
                if !choices.iter().any(|c| c.same(&r)) {
                    choices.push(r);
                }
            }
            if choices.len() > 1 {
                egui::ComboBox::from_id_salt("github_repo")
                    .selected_text(repo.full_name())
                    .show_ui(ui, |ui| {
                        for c in choices {
                            if ui
                                .selectable_label(c.same(repo), c.full_name())
                                .on_hover_text(c.web())
                                .clicked()
                                && !c.same(repo)
                            {
                                self.chosen.insert(root.to_path_buf(), c);
                                self.view = View::List;
                                self.error = None;
                            }
                        }
                    });
            } else {
                ui.strong(repo.full_name()).on_hover_text(repo.web());
            }
            if ui.button("⟳").on_hover_text("Refresh").clicked() {
                self.remotes.remove(root);
                self.error = None;
                self.forget();
            }
            if let Some(l) = self.login(&repo.host) {
                let (name, from) = (
                    l.name.clone(),
                    match l.source {
                        api::Source::Saved => "Signed in with your token".to_string(),
                        api::Source::Cli => {
                            format!("Signed in through the {} CLI", repo.forge().name())
                        }
                    },
                );
                let host = repo.host.clone();
                ui.menu_button(RichText::new(name).small(), |ui| {
                    ui.label(RichText::new(format!("{from} ({host})")).small().weak());
                    if ui.button("Sign Out").clicked() {
                        let ctx = ui.ctx().clone();
                        self.sign_out(&ctx, &host);
                        ui.close();
                    }
                });
            }
            if !self.asked.is_empty() {
                ui.busy();
            }
        });
    }

    /// Signing in, while nobody is.
    fn account_ui(&mut self, app: &App, ui: &mut Ui, host: &str) {
        let Some(Account::Out(error)) = self.accounts.get(host) else {
            return;
        };
        let error = error.clone();
        let ctx = ui.ctx().clone();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(e) = &error {
                ui.add(egui::Label::new(RichText::new(e).color(app.theme.error)).wrap());
            }
            if !self.signing_in {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Sign In...").clicked() {
                        self.signing_in = true;
                    }
                    ui.label(
                        RichText::new("to comment, review and see private repositories")
                            .small()
                            .weak(),
                    );
                });
                return;
            }
            let forge = Forge::of(host);
            ui.strong(crate::said!("Sign in to {host}"));
            let busy = self.running(&format!("sign in {host}"));
            ui.add_enabled_ui(!busy, |ui| {
                if ui
                    .button(format!("Use the {} CLI's Sign-In", forge.name()))
                    .on_hover_text(format!(
                        "Uses the account the {} program is signed in with. Its token is asked for each time and not copied.",
                        match forge {
                            Forge::GitHub => "gh",
                            Forge::GitLab => "glab",
                        }
                    ))
                    .clicked()
                {
                    self.sign_in(&ctx, host, None);
                }
                ui.label("or a personal access token:");
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.token)
                        .password(true)
                        .hint_text("Token")
                        .desired_width(f32::INFINITY),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal_wrapped(|ui| {
                    let typed = !self.token.trim().is_empty();
                    let ok = ui.add_enabled(typed, egui::Button::new("Sign In"));
                    if ok.clicked() || (enter && typed) {
                        let token = self.token.clone();
                        self.sign_in(&ctx, host, Some(token));
                    }
                    if ui
                        .button("Create Token...")
                        .on_hover_text(match forge {
                            Forge::GitHub => "Opens GitHub in the browser with the \"repo\" scope ticked. A fine-grained token works too: it needs Pull requests, Issues and Contents (read and write), and Checks and Commit statuses (read).",
                            Forge::GitLab => "Opens GitLab in the browser with the \"api\" scope ticked.",
                        })
                        .clicked()
                    {
                        let page = match forge {
                            Forge::GitHub => "settings/tokens/new?scopes=repo&description=NotepadEX",
                            Forge::GitLab => "-/user_settings/personal_access_tokens?name=NotepadEX&scopes=api",
                        };
                        self.browse(&ctx, &format!("https://{host}/{page}"));
                    }
                    if ui.button("Cancel").clicked() {
                        self.token.clear();
                        self.signing_in = false;
                    }
                });
            });
            let kept = if crate::agent::secrets::file_only_soon(ui.ctx()) {
                "The token is kept in a file in the settings folder that only you can read."
            } else {
                "The token is kept in the system's credential store."
            };
            ui.add(egui::Label::new(RichText::new(kept).small().weak()).wrap());
        });
    }

    /// Opens a page of the site in the browser.
    pub(super) fn browse(&mut self, ctx: &egui::Context, url: &str) {
        // addresses come from the server: nothing but web pages is opened
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.error = Some(format!("Not a web address: {url}"));
        } else if let Err(e) = crate::platform::open_url(ctx, url) {
            self.error = Some(format!("{url}: {e}"));
        }
    }

    // ----- the lists -------------------------------------------------------

    fn list_ui(&mut self, app: &App, ui: &mut Ui, repo: &Repo) {
        let t = app.theme;
        let ctx = ui.ctx().clone();
        let signed_in = self.login(&repo.host).is_some();
        let forge = repo.forge();
        let pulls = format!("{}s", forge.pull_title());
        ui.horizontal_wrapped(|ui| {
            for (kind, label) in [(Kind::Pulls, pulls.as_str()), (Kind::Issues, "Issues")] {
                if ui
                    .selectable_label(self.filter.kind == kind, label)
                    .clicked()
                {
                    self.filter.kind = kind;
                    if kind == Kind::Issues && self.filter.whose == Whose::ReviewRequested {
                        self.filter.whose = Whose::Everyone;
                    }
                    if kind == Kind::Issues && self.filter.which == Which::Merged {
                        self.filter.which = Which::Closed;
                    }
                }
            }
            let (label, view) = match self.filter.kind {
                Kind::Pulls => (crate::said!("New {}", forge.pull_title()), View::NewPull),
                Kind::Issues => (
                    crate::native_lang::ui("New Issue").into_owned(),
                    View::NewIssue,
                ),
            };
            if ui.button(label).clicked() {
                self.view = view;
            }
        });
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("github_which")
                .width(60.0)
                .selected_text(
                    Which::ALL
                        .iter()
                        .find(|w| w.0 == self.filter.which)
                        .map_or("", |w| w.1),
                )
                .show_ui(ui, |ui| {
                    for (w, label) in Which::ALL {
                        if w == Which::Merged && self.filter.kind == Kind::Issues {
                            continue;
                        }
                        ui.selectable_value(&mut self.filter.which, w, label);
                    }
                });
            // "me" is only known when signed in
            if !signed_in {
                self.filter.whose = Whose::Everyone;
            }
            ui.add_enabled_ui(signed_in, |ui| {
                egui::ComboBox::from_id_salt("github_whose")
                    .selected_text(self.filter.whose.label())
                    .show_ui(ui, |ui| {
                        for (w, label, _) in Whose::ALL {
                            if w == Whose::ReviewRequested && self.filter.kind == Kind::Issues {
                                continue;
                            }
                            ui.selectable_value(&mut self.filter.whose, w, label);
                        }
                    });
            });
        });
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search, then Enter (label:bug and so on work too)")
                    .desired_width(f32::INFINITY),
            )
            .lost_focus();
        if search || self.search.is_empty() {
            self.filter.text = self.search.trim().to_string();
        }
        ui.separator();
        let filter = self.filter.clone();
        let key = (repo.clone(), filter.clone());
        if !self.lists.contains_key(&key) {
            self.lists.insert(key.clone(), List::default());
            self.ask_list(&ctx, repo, &filter);
        }
        let page = self.lists.get(&key).map_or(0, |l| l.pages) + 1;
        let loading = self.running(&format!(
            "list {}",
            filter.path(repo, &self.me(&repo.host), page).0
        ));
        let mut open = None;
        let mut more = false;
        egui::ScrollArea::vertical()
            .id_salt(("github_list", filter.kind == Kind::Pulls))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(list) = self.lists.get(&key) else {
                    return;
                };
                for i in &list.items {
                    if item_row(ui, i, forge, &t).clicked() {
                        open = Some(i.number);
                    }
                }
                if let Some(e) = &list.error {
                    ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                    more = ui.button("Try Again").clicked();
                } else if loading {
                    ui.busy();
                } else if list.more {
                    more = ui.button("Load More").clicked();
                } else if list.items.is_empty() {
                    ui.label(match filter.kind {
                        Kind::Pulls => crate::said!("No {}s.", forge.pull()),
                        Kind::Issues => "No issues.".to_string(),
                    });
                }
            });
        if more {
            self.ask_list(&ctx, repo, &filter);
        }
        if let Some(n) = open {
            self.view = View::Item(filter.kind, n);
            self.error = None;
        }
    }

    // ----- a pull request or issue -----------------------------------------

    fn item_ui(&mut self, app: &mut App, ui: &mut Ui, root: &Path, key: &Key) {
        let t = app.theme;
        let ctx = ui.ctx().clone();
        self.ask_detail(&ctx, key);
        let d = self.detail(key.clone());
        let tab = d.tab;
        let forge = key.0.forge();
        let main = match &d.main.value {
            Some(Ok(m)) => m.clone(),
            other => {
                let error = other.as_ref().and_then(|r| r.as_ref().err()).cloned();
                if ui.button("⏴ Back").clicked() {
                    self.view = View::List;
                }
                match error {
                    Some(e) => {
                        ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                        if ui.button("Try Again").clicked() {
                            self.detail(key.clone()).main.want = true;
                        }
                    }
                    None => {
                        ui.busy();
                    }
                }
                return;
            }
        };
        let (item, pull) = main;
        ui.horizontal_wrapped(|ui| {
            if ui.button("⏴ Back").clicked() {
                self.view = View::List;
            }
            if let Some(p) = &pull {
                let busy = self.running(&format!("check out {}", root.display()));
                if ui
                    .add_enabled(!busy, egui::Button::new("Check Out"))
                    .on_hover_text(format!(
                        "Fetch the {}'s changes and switch to them. Uncommitted changes that would be overwritten stop it.",
                        forge.pull()
                    ))
                    .clicked()
                {
                    self.error = None;
                    // the job is the panel's: its state is lent back for it
                    std::mem::swap(self, &mut app.git.github);
                    check_out(app, &ctx, root, &key.0, key.1, p);
                    std::mem::swap(self, &mut app.git.github);
                }
            }
            if ui
                .button(crate::said!("Open on {}", forge.name()))
                .on_hover_text(&item.web)
                .clicked()
            {
                self.browse(&ctx, &item.web);
            }
        });
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "{} {}{}",
                    item.title,
                    forge.sign(item.pull),
                    item.number
                ))
                .strong()
                .size(15.0),
            )
            .wrap(),
        );
        ui.horizontal_wrapped(|ui| {
            badge(ui, item.state.name(), state_colour(item.state, &t));
            ui.label(RichText::new(format!("{}, {}", item.author, ago(&item.created))).small());
            for l in &item.labels {
                label_badge(ui, l);
            }
        });
        self.finish_ui(app, ui, key, &item, pull.as_ref());
        let Some(pull) = pull else {
            self.conversation_ui(app, ui, key, &item);
            return;
        };
        ui.horizontal_wrapped(|ui| {
            let from = match &pull.head_repo {
                Some(r) if r.eq_ignore_ascii_case(&key.0.full_name()) => pull.head_ref.clone(),
                Some(r) => format!(
                    "{}:{}",
                    r.rsplit_once('/').map_or(r.as_str(), |(owner, _)| owner),
                    pull.head_ref
                ),
                None => format!("{} (deleted or private repository)", pull.head_ref),
            };
            let commits = match pull.commits {
                Some(1) => ", 1 commit".to_string(),
                Some(n) => format!(", {n} commits"),
                None => String::new(),
            };
            ui.label(
                RichText::new(crate::said!("{from} into {}{commits}", pull.base_ref))
                    .small()
                    .weak(),
            );
            if matches!(item.state, State::Open | State::Draft) {
                let note = match pull.ready {
                    Ready::Conflicts => Some(("Conflicts with the base branch", RED)),
                    Ready::Behind => Some(("Behind the base branch", AMBER)),
                    Ready::Blocked(why) => Some((why, AMBER)),
                    Ready::Unstable => Some(("Some checks failed or are not done", AMBER)),
                    Ready::Yes => Some(("Ready to merge", GREEN)),
                    Ready::Checking | Ready::Unknown => None,
                };
                if let Some((text, colour)) = note {
                    ui.label(RichText::new(text).small().color(colour));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let files = crate::said!("Files ({})", pull.files);
            for (which, label) in [
                (Tab::Conversation, "Conversation"),
                (Tab::Files, files.as_str()),
                (Tab::Checks, "Checks"),
            ] {
                if ui.selectable_label(tab == which, label).clicked() {
                    self.detail(key.clone()).tab = which;
                }
            }
            // GitLab's are counted once the files are there
            let lines = pull.lines.or_else(|| {
                let f = self.details.get(key)?.files.ok()?;
                Some(
                    f.files
                        .iter()
                        .fold((0, 0), |(a, d), f| (a + f.additions, d + f.deletions)),
                )
            });
            if let Some((added, deleted)) = lines {
                ui.label(RichText::new(format!("+{added}")).color(GREEN));
                ui.label(RichText::new(format!("−{deleted}")).color(RED));
            }
        });
        ui.separator();
        match tab {
            Tab::Conversation => self.conversation_ui(app, ui, key, &item),
            Tab::Files => self.files_ui(app, ui, root, key, &item),
            Tab::Checks => self.checks_ui(app, ui, key),
        }
    }

    fn conversation_ui(&mut self, app: &App, ui: &mut Ui, key: &Key, item: &Item) {
        let t = app.theme;
        let ctx = ui.ctx().clone();
        let signed_in = self.login(&key.0.host).is_some();
        let sending = self.running(&sending(key));
        let mut send = false;
        egui::ScrollArea::vertical()
            .id_salt(("github_conversation", key.1, key.2))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if item.body.trim().is_empty() {
                    ui.label(RichText::new("No description.").weak());
                } else {
                    markdown(ui, &mut self.markdown, ("github_body", key.1), &item.body);
                }
                let d = self.details.entry(key.clone()).or_default();
                match &d.conversation.value {
                    None => {
                        ui.busy();
                    }
                    Some(Err(e)) => {
                        ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                    }
                    Some(Ok(list)) => {
                        for (i, c) in list.iter().enumerate() {
                            comment_box(
                                ui,
                                &mut self.markdown,
                                ("github_comment", key.1, i),
                                (&c.author, c.did, &c.created),
                                &c.body,
                                &t,
                            );
                        }
                    }
                }
                ui.add_space(6.0);
                if !signed_in {
                    ui.label(RichText::new("Sign in to comment.").weak());
                    return;
                }
                let draft = self.drafts.of(key);
                let field = ui.add(
                    egui::TextEdit::multiline(&mut draft.comment)
                        .hint_text("Comment (Markdown)")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                let written = !draft.comment.trim().is_empty();
                if field.lost_focus() {
                    self.drafts.save();
                }
                send = ui
                    .add_enabled(written && !sending, egui::Button::new("Comment"))
                    .clicked();
                ui.add_space(8.0);
            });
        if send {
            self.error = None;
            let body = self.drafts.of(key).comment.clone();
            self.post_comment(&ctx, key, body);
        }
    }

    fn checks_ui(&mut self, app: &App, ui: &mut Ui, key: &Key) {
        let t = app.theme;
        let ctx = ui.ctx().clone();
        let mut open = None;
        let d = self.detail(key.clone());
        egui::ScrollArea::vertical()
            .id_salt(("github_checks", key.1))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let list = match &d.checks.value {
                    None => {
                        ui.busy();
                        return;
                    }
                    Some(Err(e)) => {
                        ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                        return;
                    }
                    Some(Ok(l)) => l,
                };
                if list.is_empty() {
                    ui.label("No checks ran on the newest commit.");
                    return;
                }
                let count = |o| list.iter().filter(|c| c.outcome == o).count();
                let (failed, running) = (count(Outcome::Failed), count(Outcome::Running));
                ui.strong(if failed > 0 {
                    crate::said!("{failed} of {} failed", list.len())
                } else if running > 0 {
                    format!("{running} of {} still running", list.len())
                } else {
                    crate::native_lang::ui("No check failed").into_owned()
                });
                for c in list {
                    let (sign, colour) = match c.outcome {
                        Outcome::Failed => ("✖", RED),
                        Outcome::Running => ("●", AMBER),
                        Outcome::Passed => ("✔", GREEN),
                        Outcome::Other => ("−", t.dim_text),
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(sign).color(colour));
                        let link = !c.web.is_empty();
                        let text = RichText::new(&c.name);
                        let resp = if link {
                            ui.add(egui::Link::new(text))
                                .on_hover_text("Open in the browser")
                        } else {
                            ui.label(text)
                        };
                        if link && resp.clicked() {
                            open = Some(c.web.clone());
                        }
                        ui.add(
                            egui::Label::new(RichText::new(&c.detail).small().weak()).truncate(),
                        );
                    });
                }
            });
        if let Some(url) = open {
            self.browse(&ctx, &url);
        }
    }

    // ----- the forms -------------------------------------------------------

    fn new_pull_ui(
        &mut self,
        app: &mut App,
        ui: &mut Ui,
        root: &Path,
        repo: &Repo,
        remotes: &[local::Remote],
    ) {
        let ctx = ui.ctx().clone();
        let forge = repo.forge();
        self.form_head(ui, &crate::said!("New {}", forge.pull_title()));
        let Some(status) = app.git.repos.get(root).cloned() else {
            ui.busy();
            return;
        };
        if status.branch == "(detached)" {
            ui.label(format!(
                "No branch is checked out. Switch to the branch the {} is for.",
                forge.pull()
            ));
            return;
        }
        let Some(info) = self.infos.get(repo).and_then(Slot::ok).cloned() else {
            match self.infos.get(repo).and_then(|s| s.value.as_ref()) {
                Some(Err(e)) => {
                    ui.add(egui::Label::new(RichText::new(e).color(app.theme.error)).wrap());
                }
                _ => {
                    ui.busy();
                }
            }
            return;
        };
        let branch = status.branch.clone();
        let made_for = (root.to_path_buf(), branch.clone(), repo.clone());
        if self.pull_form.made_for.as_ref() != Some(&made_for) {
            self.pull_form.made_for = Some(made_for);
            self.pull_form.base = info.default_branch.clone();
            if !self.pull_form.touched {
                let base = remotes
                    .iter()
                    .find(|r| r.repo.same(repo))
                    .map(|r| format!("{}/{}", r.name, info.default_branch));
                self.propose(&ctx, root, &branch, base);
            }
        }
        let new = NewPull {
            root: root.to_path_buf(),
            remote: push_remote(app, root, remotes),
            branch: branch.clone(),
        };
        let same = new.remote.repo.same(repo) && branch == self.pull_form.base;
        let signed_in = self.login(&repo.host).is_some();
        let busy = self.running("create");
        let mut create = false;
        egui::ScrollArea::vertical()
            .id_salt("github_new_pull")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let form = &mut self.pull_form;
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::said!("{} into", new.head(repo)));
                    egui::ComboBox::from_id_salt("github_base")
                        .selected_text(form.base.clone())
                        .show_ui(ui, |ui| {
                            for b in &info.branches {
                                ui.selectable_value(&mut form.base, b.clone(), b);
                            }
                        });
                });
                form_fields(ui, form);
                ui.checkbox(&mut form.draft, "Draft")
                    .on_hover_text("Not ready to be reviewed yet");
                let uncommitted = status.files.len();
                if uncommitted > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{uncommitted} changed file{} not committed, and will not be in it.",
                            if uncommitted == 1 { " is" } else { "s are" }
                        ))
                        .small()
                        .color(AMBER),
                    );
                }
                if same {
                    ui.label(
                        RichText::new(format!(
                            "{branch} is the branch it would go into. Create a branch for your commits first (Git Panel)."
                        ))
                        .color(AMBER),
                    );
                }
                if !signed_in {
                    ui.label(format!("Sign in to create a {}.", forge.pull()));
                }
                let ok = signed_in && !busy && !same && !form.title.trim().is_empty();
                create = ui
                    .add_enabled(ok, egui::Button::new(format!("Push and Create {}", forge.pull_title())))
                    .on_hover_text(format!(
                        "Pushes {branch} to {} if it is not there yet, then opens the {}",
                        new.remote.name,
                        forge.pull()
                    ))
                    .clicked();
            });
        if create {
            self.error = None;
            self.create(&ctx, repo, Some(new));
        }
    }

    fn new_issue_ui(&mut self, app: &App, ui: &mut Ui, repo: &Repo) {
        self.form_head(ui, "New Issue");
        form_fields(ui, &mut self.issue_form);
        let signed_in = self.login(&repo.host).is_some();
        if !signed_in {
            ui.label(RichText::new("Sign in to create an issue.").color(app.theme.dim_text));
        }
        let ok = signed_in && !self.running("create") && !self.issue_form.title.trim().is_empty();
        if ui
            .add_enabled(ok, egui::Button::new("Create Issue"))
            .clicked()
        {
            self.error = None;
            let ctx = ui.ctx().clone();
            self.create(&ctx, repo, None);
        }
    }

    fn form_head(&mut self, ui: &mut Ui, title: &str) {
        ui.horizontal(|ui| {
            if ui.button("⏴ Back").clicked() {
                self.view = View::List;
            }
            ui.strong(title);
        });
        ui.separator();
    }
}

/// The remote a branch is pushed to: the one it tracks, else "origin",
/// else the first.
fn push_remote(app: &App, root: &Path, remotes: &[local::Remote]) -> local::Remote {
    let upstream = app.git.repos.get(root).and_then(|s| s.upstream.clone());
    let names: Vec<String> = remotes.iter().map(|r| r.name.clone()).collect();
    let name = crate::git::permalink::pick_remote(upstream.as_deref(), &names);
    remotes
        .iter()
        .find(|r| Some(r.name.as_str()) == name)
        .unwrap_or(&remotes[0])
        .clone()
}

fn form_fields(ui: &mut Ui, form: &mut Form) {
    let title = ui.add(
        egui::TextEdit::singleline(&mut form.title)
            .hint_text("Title")
            .desired_width(f32::INFINITY),
    );
    let body = ui.add(
        egui::TextEdit::multiline(&mut form.body)
            .hint_text("Description (Markdown)")
            .desired_rows(10)
            .desired_width(f32::INFINITY),
    );
    form.touched |= title.changed() || body.changed();
}

/// A row of the lists: the state's dot, the title, and under it the
/// number, author, age and labels.
fn item_row(ui: &mut Ui, i: &Item, forge: Forge, t: &Theme) -> egui::Response {
    let sign = forge.sign(i.pull);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let h = font.size + small.size + 16.0;
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    crate::a11y::item(
        &resp,
        &format!("{} {sign}{}, {}", i.title, i.number, i.state.name()),
        false,
    );
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect);
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, 2.0, t.hot_bg);
    }
    let left = rect.left() + 20.0;
    p.circle_filled(
        egui::pos2(rect.left() + 10.0, rect.top() + 5.0 + font.size / 2.0),
        4.5,
        state_colour(i.state, t),
    );
    let line = |text: String, font: egui::FontId, colour| {
        let mut job = egui::text::LayoutJob::simple_singleline(text, font, colour);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - left - 4.0);
        p.layout_job(job)
    };
    let title = line(i.title.clone(), font.clone(), t.text);
    p.galley(egui::pos2(left, rect.top() + 3.0), title, t.text);
    let mut about = format!("{sign}{} {}, {}", i.number, i.author, ago(&i.created));
    if i.state == State::Draft {
        about.push_str(" · draft");
    }
    for l in &i.labels {
        about.push_str(&format!(" · {}", l.name));
    }
    let about = line(about, small, t.dim_text);
    p.galley(
        egui::pos2(left, rect.top() + font.size + 9.0),
        about,
        t.dim_text,
    );
    resp.on_hover_text(format!("{} ({})", i.title, i.state.name()))
}

fn badge(ui: &mut Ui, text: &str, colour: Color32) {
    egui::Frame::new()
        .fill(colour.gamma_multiply(0.22))
        .stroke(egui::Stroke::new(1.0, colour.gamma_multiply(0.8)))
        .corner_radius(3.0)
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| ui.label(RichText::new(text).small()));
}

fn label_badge(ui: &mut Ui, l: &Label) {
    let [r, g, b] = l.colour;
    badge(ui, &l.name, Color32::from_rgb(r, g, b));
}

/// Text of a pull request, issue or comment.
pub fn markdown(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    id: impl egui::AsIdSalt,
    text: &str,
) {
    crate::md_images::install(ui.ctx());
    let text = model::without_comments(text);
    ui.push_id(id, |ui| {
        // the panel's texts are all of one size and strength otherwise
        let style = ui.style_mut();
        let body = style
            .text_styles
            .get(&egui::TextStyle::Body)
            .map_or(13.0, |f| f.size);
        if let Some(f) = style.text_styles.get_mut(&egui::TextStyle::Heading) {
            f.size = body * 1.5;
        }
        let strong = if ui.visuals().dark_mode {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        ui.visuals_mut().widgets.active.fg_stroke.color = strong;
        let html = |ui: &mut Ui, html: &str| {
            if !crate::md_images::html_images(html).is_empty() {
                return crate::markdown::html_block(ui, html, "");
            }
            // "<details><summary>More</summary>": what it says
            let text = model::without_tags(html);
            if !text.trim().is_empty() {
                ui.label(text.trim());
            }
        };
        egui_commonmark::CommonMarkViewer::new()
            .max_image_width(Some(ui.available_width().max(16.0) as usize))
            .render_html_fn(Some(&html))
            .show(ui, cache, text.trim());
    });
}

/// A comment: who, what they did and when, and its text.
pub fn comment_box(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    id: impl egui::AsIdSalt,
    (author, did, created): (&str, &str, &str),
    body: &str,
    t: &Theme,
) {
    ui.add_space(4.0);
    egui::Frame::group(ui.style())
        .fill(t.soft_bg)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.strong(author);
                let colour = match did {
                    "approved these changes" => GREEN,
                    "requested changes" => RED,
                    _ => t.dim_text,
                };
                // (after an empty label the next one is drawn over the name)
                if !did.is_empty() {
                    ui.label(RichText::new(did).small().color(colour));
                }
                ui.label(RichText::new(ago(created)).small().weak());
            });
            if !body.trim().is_empty() {
                markdown(ui, cache, id, body);
            }
        });
}
