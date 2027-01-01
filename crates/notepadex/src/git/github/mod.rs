//! View > Git > Pull Requests and Issues: the pull requests and issues of
//! the repository on GitHub, or the merge requests and issues on GitLab,
//! beside the code. Read a pull request's conversation, files and checks,
//! comment on its lines, submit a review, check it out, open a new one,
//! and merge, close and label it.
//!
//! * [`api`]: requests to the REST APIs, and the token.
//! * [`model`]: what the answers are read into.
//! * [`gitlab`]: GitLab's side of every request; GitHub's is here.
//! * [`finish`]: merging, closing, reopening and labelling.
//! * [`local`]: git's part: remotes, checking out, pushing.
//! * [`drafts`]: reviews not submitted yet, kept between runs.
//! * [`ui`] and [`files_ui`]: the panel.
//!
//! Requests run on threads of their own; what they found is taken in
//! between two frames ([`frame`]).

mod api;
mod drafts;
mod files_ui;
mod finish;
mod gitlab;
mod local;
mod model;
mod ui;

use crate::app::App;
use api::{Client, Login};
use model::{
    Check, Comment, File, Forge, Info, Item, LineComment, Outcome, Pull, Ready, Repo, Side, State,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

pub use ui::panel_ui;

/// What a finished job does to the program.
type Apply = Box<dyn FnOnce(&mut App, &egui::Context) + Send>;
/// A finished job: its name in `asked`, and what it does.
type Done = (String, Apply);

/// A pull request or issue: its repository and number, and which of the
/// two it is, as GitLab counts them apart.
type Key = (Repo, u64, Kind);

/// Something loaded from the server.
struct Slot<T> {
    value: Option<Result<T, String>>,
    /// To be asked for (again); what is there is shown until it comes.
    want: bool,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Slot {
            value: None,
            want: true,
        }
    }
}

impl<T> Slot<T> {
    fn set(&mut self, r: Result<T, String>) {
        // a refresh that fails keeps what was read before
        if r.is_ok() || !matches!(self.value, Some(Ok(_))) {
            self.value = Some(r);
        }
    }

    fn ok(&self) -> Option<&T> {
        self.value.as_ref()?.as_ref().ok()
    }
}

enum Account {
    Out(Option<String>),
    In(Login),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
enum Kind {
    #[default]
    Pulls,
    Issues,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
enum Which {
    #[default]
    Open,
    Closed,
    /// Pull requests only. GitHub's closed ones hold them too.
    Merged,
    All,
}

impl Which {
    const ALL: [(Which, &'static str); 4] = [
        (Which::Open, "Open"),
        (Which::Closed, "Closed"),
        (Which::Merged, "Merged"),
        (Which::All, "All"),
    ];

    fn api(self) -> &'static str {
        match self {
            Which::Open => "open",
            Which::Closed => "closed",
            Which::Merged => "merged",
            Which::All => "all",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
enum Whose {
    #[default]
    Everyone,
    Mine,
    Assigned,
    ReviewRequested,
}

impl Whose {
    const ALL: [(Whose, &'static str, &'static str); 4] = [
        (Whose::Everyone, "Everyone's", ""),
        (Whose::Mine, "Created by me", "author:@me"),
        (Whose::Assigned, "Assigned to me", "assignee:@me"),
        (
            Whose::ReviewRequested,
            "Waiting for my review",
            "review-requested:@me",
        ),
    ];

    fn label(self) -> &'static str {
        Whose::ALL.iter().find(|w| w.0 == self).map_or("", |w| w.1)
    }

    fn term(self) -> &'static str {
        Whose::ALL.iter().find(|w| w.0 == self).map_or("", |w| w.2)
    }
}

/// What a list shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
struct Filter {
    kind: Kind,
    which: Which,
    whose: Whose,
    text: String,
}

/// How many entries a page of the lists has.
const LIST_PAGE: usize = 50;

impl Filter {
    /// The request for page `page` of the list. Plain lists come from the
    /// repository; anything narrower is a search. `me` is who is signed in.
    fn path(&self, repo: &Repo, me: &str, page: usize) -> (String, bool) {
        if repo.forge() == Forge::GitLab {
            return (gitlab::list_path(self, repo, me, page), false);
        }
        let paging = format!("per_page={LIST_PAGE}&page={page}");
        if self.whose == Whose::Everyone
            && self.text.trim().is_empty()
            && self.which != Which::Merged
        {
            let list = match self.kind {
                Kind::Pulls => "pulls",
                Kind::Issues => "issues",
            };
            let rest = format!("{list}?state={}&{paging}", self.which.api());
            return (api::path(repo, &rest), false);
        }
        let mut q = format!(
            "repo:{} is:{}",
            repo.full_name(),
            match self.kind {
                Kind::Pulls => "pr",
                Kind::Issues => "issue",
            }
        );
        if self.which != Which::All {
            q.push_str(&format!(" is:{}", self.which.api()));
        }
        for t in [self.whose.term(), self.text.trim()] {
            if !t.is_empty() {
                q.push_str(&format!(" {t}"));
            }
        }
        (
            format!("search/issues?q={}&sort=created&{paging}", api::encode(&q)),
            true,
        )
    }
}

#[derive(Default)]
struct List {
    items: Vec<Item>,
    /// Pages read so far.
    pages: usize,
    /// There may be more pages.
    more: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Conversation,
    Files,
    Checks,
}

/// The files of a pull request, and the commit they were read at, which
/// the comments on them are sent with.
#[derive(Clone)]
struct Files {
    sha: String,
    /// The commits the changes are between, on GitLab.
    refs: gitlab::Refs,
    files: Arc<Vec<File>>,
}

/// A pull request or issue that was opened.
#[derive(Default)]
struct Detail {
    main: Slot<(Item, Option<Pull>)>,
    conversation: Slot<Vec<Comment>>,
    files: Slot<Files>,
    line_comments: Slot<Vec<LineComment>>,
    checks: Slot<Vec<Check>>,
    /// When the checks were last asked for.
    checked: f64,
    /// When it was last asked for, and how often it was asked again only
    /// to learn whether it can be merged.
    asked: f64,
    looked: u32,
    tab: Tab,
    /// The files whose changes are shown.
    open: HashSet<String>,
    viewed: HashSet<String>,
    /// How far the changes are scrolled sideways.
    scroll_x: f32,
}

impl Detail {
    fn refresh(&mut self) {
        self.main.want = true;
        self.looked = 0;
        self.conversation.want = true;
        self.files.want = true;
        self.line_comments.want = true;
        self.checks.want = true;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum View {
    #[default]
    List,
    Item(Kind, u64),
    NewPull,
    NewIssue,
}

/// A comment being written on a line (or an answer to one).
#[derive(Debug, Clone, PartialEq)]
struct Composer {
    key: Key,
    path: String,
    side: Side,
    line: usize,
    /// The first line, for a comment on several.
    start: Option<usize>,
    reply_to: Option<u64>,
    text: String,
    /// Just opened: takes the keyboard.
    fresh: bool,
}

/// The new pull request or issue being written.
#[derive(Default)]
struct Form {
    title: String,
    body: String,
    base: String,
    draft: bool,
    /// The user typed in it: it is not filled in again.
    touched: bool,
    /// The branch and repository it was filled in for.
    made_for: Option<(PathBuf, String, Repo)>,
}

/// A command waiting for the repository to be known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    NewPull,
    OfBranch,
}

#[derive(Default)]
pub struct GitHub {
    channel: Option<(Sender<Done>, Receiver<Done>)>,
    /// The jobs under way, by what they do.
    asked: HashSet<String>,
    remotes: HashMap<PathBuf, Vec<local::Remote>>,
    /// The repository picked for each folder, when not the first.
    chosen: HashMap<PathBuf, Repo>,
    accounts: HashMap<String, Account>,
    infos: HashMap<Repo, Slot<Info>>,
    /// The labels each repository has.
    labels: HashMap<Repo, Slot<Vec<model::Label>>>,
    /// The merge being prepared, and the labels being changed.
    merging: Option<finish::Merging>,
    labelling: Option<finish::Labelling>,
    /// How the last one was merged.
    way: Option<model::Way>,
    view: View,
    filter: Filter,
    /// The search field, applied with Enter.
    search: String,
    lists: HashMap<(Repo, Filter), List>,
    details: HashMap<Key, Detail>,
    drafts: drafts::Drafts,
    composer: Option<Composer>,
    pull_form: Form,
    issue_form: Form,
    token: String,
    /// The sign-in fields are shown.
    signing_in: bool,
    /// What went wrong last.
    error: Option<String>,
    markdown: egui_commonmark::CommonMarkCache,
    wish: Option<Wish>,
}

/// Every frame: takes in what the jobs found.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let done: Vec<Done> = match &app.git.github.channel {
        Some((_, rx)) => rx.try_iter().collect(),
        None => return,
    };
    for (key, apply) in done {
        app.git.github.asked.remove(&key);
        apply(app, ctx);
    }
}

/// Runs a command of the Git menu that is the panel's.
pub fn run(app: &mut App, _ctx: &egui::Context, id: i32) {
    use crate::panels::Panel;
    if id == super::CMD_GITHUB_PANEL {
        app.panels.toggle(Panel::GitHub);
        return;
    }
    app.panels.show(Panel::GitHub);
    app.git.github.wish = Some(if id == super::CMD_GITHUB_NEW_PULL {
        Wish::NewPull
    } else {
        Wish::OfBranch
    });
}

/// Requests to the server and what becomes of their answers.
impl GitHub {
    /// Runs `job` on a thread, unless the one named `key` is still running.
    fn spawn(
        &mut self,
        ctx: &egui::Context,
        key: String,
        job: impl FnOnce() -> Apply + Send + 'static,
    ) {
        if !self.asked.insert(key.clone()) {
            return;
        }
        let tx = self
            .channel
            .get_or_insert_with(std::sync::mpsc::channel)
            .0
            .clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((key, job()));
            ctx.request_repaint();
        });
    }

    /// Asks the server with `work` and hands what it says to `done`.
    fn ask<T: Send + 'static>(
        &mut self,
        ctx: &egui::Context,
        key: String,
        host: &str,
        work: impl FnOnce(&Client) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut App, &egui::Context, Result<T, String>) + Send + 'static,
    ) {
        let login = self.login(host).cloned();
        let host = host.to_string();
        self.spawn(ctx, key, move || {
            let r = work(&Client::new(&host, login.as_ref()));
            Box::new(move |app, ctx| done(app, ctx, r))
        });
    }

    fn login(&self, host: &str) -> Option<&Login> {
        match self.accounts.get(host) {
            Some(Account::In(l)) => Some(l),
            _ => None,
        }
    }

    fn running(&self, key: &str) -> bool {
        self.asked.contains(key)
    }

    /// Forgets what was read, to read it again.
    fn forget(&mut self) {
        self.lists.clear();
        self.infos.clear();
        self.labels.clear();
        for d in self.details.values_mut() {
            d.refresh();
        }
    }

    fn ask_remotes(&mut self, ctx: &egui::Context, root: &Path) {
        let root = root.to_path_buf();
        self.spawn(ctx, format!("remotes {}", root.display()), move || {
            let list = local::remotes(&root);
            Box::new(move |app, _| {
                app.git.github.remotes.insert(root, list);
            })
        });
    }

    fn ask_account(&mut self, ctx: &egui::Context, host: &str) {
        let host = host.to_string();
        self.spawn(ctx, format!("account {host}"), move || {
            let account = match api::saved_login(&host) {
                Ok(Some(l)) => Account::In(l),
                Ok(None) => Account::Out(None),
                Err(e) => Account::Out(Some(e)),
            };
            Box::new(move |app, _| {
                app.git.github.accounts.insert(host, account);
            })
        });
    }

    fn sign_in(&mut self, ctx: &egui::Context, host: &str, token: Option<String>) {
        let host = host.to_string();
        self.spawn(ctx, format!("sign in {host}"), move || {
            let r = api::sign_in(&host, token);
            Box::new(move |app, _| {
                let gh = &mut app.git.github;
                gh.accounts.insert(
                    host,
                    match r {
                        Ok(l) => {
                            gh.token.clear();
                            gh.signing_in = false;
                            Account::In(l)
                        }
                        Err(e) => Account::Out(Some(e)),
                    },
                );
                gh.forget();
            })
        });
    }

    fn sign_out(&mut self, ctx: &egui::Context, host: &str) {
        let host = host.to_string();
        self.spawn(ctx, format!("sign out {host}"), move || {
            let r = api::sign_out(&host);
            Box::new(move |app, _| {
                let gh = &mut app.git.github;
                gh.accounts.insert(host, Account::Out(r.err()));
                // what the account could see goes with it
                gh.forget();
                gh.details.clear();
                gh.view = View::List;
            })
        });
    }

    fn ask_info(&mut self, ctx: &egui::Context, repo: &Repo) {
        let slot = self.infos.entry(repo.clone()).or_default();
        if !std::mem::take(&mut slot.want) {
            return;
        }
        let (r, to) = (repo.clone(), repo.clone());
        self.ask(
            ctx,
            format!("info {}", repo.web()),
            &repo.host,
            move |c| {
                if r.forge() == Forge::GitLab {
                    return gitlab::info(c, &r);
                }
                let v = c.get(&api::path(&r, ""))?;
                let mut info = model::info(&r.host, &v);
                info.branches = c
                    .all(&api::path(&r, "branches"), None, 5)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|b| b["name"].as_str().map(str::to_string))
                    .collect();
                Ok(info)
            },
            move |app, _, r| app.git.github.infos.entry(to).or_default().set(r),
        );
    }

    /// Reads the next page of a list.
    fn ask_list(&mut self, ctx: &egui::Context, repo: &Repo, filter: &Filter) {
        let key = (repo.clone(), filter.clone());
        let page = self.lists.get(&key).map_or(0, |l| l.pages) + 1;
        let (path, search) = filter.path(repo, &self.me(&repo.host), page);
        let kind = filter.kind;
        let forge = repo.forge();
        self.ask(
            ctx,
            format!("list {path}"),
            &repo.host,
            move |c| {
                let mut v = c.get(&path)?;
                let v = if search { v["items"].take() } else { v };
                let all = v.as_array().map_or(0, Vec::len);
                let items: Vec<Item> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| match forge {
                        Forge::GitHub => model::item(v),
                        Forge::GitLab => gitlab::item(v, kind),
                    })
                    // the repository's issues hold its pull requests too
                    .filter(|i| i.pull == (kind == Kind::Pulls))
                    .collect();
                Ok((items, all == LIST_PAGE))
            },
            move |app, _, r| {
                let list = app.git.github.lists.entry(key).or_default();
                // the list was read anew meanwhile
                if list.pages + 1 != page {
                    return;
                }
                list.error = None;
                match r {
                    Ok((items, more)) => {
                        list.pages = page;
                        list.more = more;
                        for i in items {
                            // a new entry moves the pages: no doubles
                            if !list.items.iter().any(|o| o.number == i.number) {
                                list.items.push(i);
                            }
                        }
                    }
                    Err(e) => list.error = Some(e),
                }
            },
        );
    }

    /// Asks for what tab `tab` of a pull request or issue shows and is not
    /// there yet.
    fn ask_detail(&mut self, ctx: &egui::Context, key: &Key) {
        let (repo, n, kind) = key.clone();
        let forge = repo.forge();
        let sign = forge.sign(kind == Kind::Pulls);
        let name = |what: &str| format!("{what} {} {sign}{n}", repo.web());
        let now = ctx.input(|i| i.time);
        let d = self.details.entry(key.clone()).or_default();
        // whether it can be merged is worked out only once someone asks
        let checking = matches!(d.main.ok(), Some((i, Some(p)))
            if p.ready == Ready::Checking && matches!(i.state, State::Open | State::Draft));
        if checking && d.looked < 6 {
            let wait = 3.0 + 2.0 * f64::from(d.looked);
            if now - d.asked > wait {
                d.main.want = true;
                d.looked += 1;
            }
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait + 0.1));
        }
        let main = std::mem::take(&mut d.main.want);
        if main {
            d.asked = now;
        }
        let (pull, sha) = match d.main.ok() {
            Some((i, p)) => (Some(i.pull), p.as_ref().map(|p| p.head_sha.clone())),
            None => (None, None),
        };
        let tab = d.tab;
        let conversation =
            pull.is_some() && tab == Tab::Conversation && std::mem::take(&mut d.conversation.want);
        let files = pull == Some(true) && tab == Tab::Files && std::mem::take(&mut d.files.want);
        let line_comments =
            pull == Some(true) && tab == Tab::Files && std::mem::take(&mut d.line_comments.want);
        // checks under way are looked at again
        let running = d
            .checks
            .ok()
            .is_some_and(|l| l.iter().any(|c| c.outcome == Outcome::Running));
        if tab == Tab::Checks && running {
            if now - d.checked > 20.0 {
                d.checks.want = true;
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(20));
        }
        let checks =
            sha.is_some() && tab == Tab::Checks && !main && std::mem::take(&mut d.checks.want);
        if checks {
            d.checked = now;
        }

        if main {
            let (r, to) = (repo.clone(), key.clone());
            self.ask(
                ctx,
                name("item"),
                &repo.host,
                move |c| {
                    if forge == Forge::GitLab {
                        return gitlab::read_item(c, &r, kind, n);
                    }
                    // every pull request is an issue too, not the reverse
                    let v = c.get(&api::path(&r, &format!("issues/{n}")))?;
                    let mut item = model::item(&v).ok_or_else(|| c.unread())?;
                    let mut pull = None;
                    if item.pull {
                        let v = c.get(&api::path(&r, &format!("pulls/{n}")))?;
                        item = model::item(&v).ok_or_else(|| c.unread())?;
                        pull = model::pull(&v);
                    }
                    Ok((item, pull))
                },
                move |app, _, r| app.git.github.detail(to).main.set(r),
            );
        }
        if conversation {
            let (r, to) = (repo.clone(), key.clone());
            self.ask(
                ctx,
                name("conversation"),
                &repo.host,
                move |c| {
                    if forge == Forge::GitLab {
                        return gitlab::conversation(c, &r, kind, n);
                    }
                    let mut list: Vec<Comment> = c
                        .all(&api::path(&r, &format!("issues/{n}/comments")), None, 10)?
                        .iter()
                        .map(model::comment)
                        .collect();
                    if pull == Some(true) {
                        let reviews =
                            c.all(&api::path(&r, &format!("pulls/{n}/reviews")), None, 10)?;
                        list.extend(reviews.iter().filter_map(model::review));
                    }
                    // times are written so that they sort as texts
                    list.sort_by(|a, b| a.created.cmp(&b.created));
                    Ok(list)
                },
                move |app, _, r| app.git.github.detail(to).conversation.set(r),
            );
        }
        if files {
            let (r, to) = (repo.clone(), key.clone());
            self.ask(
                ctx,
                name("files"),
                &repo.host,
                move |c| {
                    if forge == Forge::GitLab {
                        return gitlab::files(c, &r, n);
                    }
                    let v = c.get(&api::path(&r, &format!("pulls/{n}")))?;
                    let sha = model::pull(&v).ok_or_else(|| c.unread())?.head_sha;
                    // GitHub lists 3000 files at most
                    let files: Vec<File> = c
                        .all(&api::path(&r, &format!("pulls/{n}/files")), None, 30)?
                        .iter()
                        .filter_map(model::file)
                        .collect();
                    Ok(Files {
                        sha,
                        refs: gitlab::Refs::default(),
                        files: Arc::new(files),
                    })
                },
                move |app, _, r| {
                    let d = app.git.github.detail(to);
                    let first = d.files.ok().is_none();
                    d.files.set(r);
                    // a small pull request shows all its changes at once
                    if let (true, Some(f)) = (first, d.files.ok()) {
                        let rows: usize = f.files.iter().map(|f| f.rows.len()).sum();
                        if rows <= 600 {
                            d.open = f.files.iter().map(|f| f.path.clone()).collect();
                        }
                    }
                },
            );
        }
        if line_comments {
            let (r, to) = (repo.clone(), key.clone());
            self.ask(
                ctx,
                name("line comments"),
                &repo.host,
                move |c| {
                    if forge == Forge::GitLab {
                        return gitlab::line_comments(c, &r, n);
                    }
                    let list = c.all(&api::path(&r, &format!("pulls/{n}/comments")), None, 10)?;
                    Ok(list.iter().filter_map(model::line_comment).collect())
                },
                move |app, _, r| app.git.github.detail(to).line_comments.set(r),
            );
        }
        if let (true, Some(sha)) = (checks, sha) {
            let (r, to) = (repo.clone(), key.clone());
            self.ask(
                ctx,
                name("checks"),
                &repo.host,
                move |c| {
                    let mut list = if forge == Forge::GitLab {
                        gitlab::checks(c, &r, n)?
                    } else {
                        github_checks(c, &r, &sha)?
                    };
                    // the failed ones first
                    list.sort_by(|a, b| {
                        (a.outcome as u8, &a.name).cmp(&(b.outcome as u8, &b.name))
                    });
                    Ok(list)
                },
                move |app, _, r| app.git.github.detail(to).checks.set(r),
            );
        }
    }

    fn detail(&mut self, key: Key) -> &mut Detail {
        self.details.entry(key).or_default()
    }

    /// The name of who is signed in to `host`.
    fn me(&self, host: &str) -> String {
        self.login(host).map(|l| l.name.clone()).unwrap_or_default()
    }

    /// Posts a comment in the conversation.
    fn post_comment(&mut self, ctx: &egui::Context, key: &Key, body: String) {
        let (repo, n, kind) = key.clone();
        let (to, sent) = (key.clone(), body.clone());
        let site = repo.forge().name();
        self.ask(
            ctx,
            sending(key),
            &repo.host.clone(),
            move |c| {
                if repo.forge() == Forge::GitLab {
                    return gitlab::comment_on(c, &repo, kind, n, &body);
                }
                c.post(
                    &api::path(&repo, &format!("issues/{n}/comments")),
                    &serde_json::json!({ "body": body }),
                )
                .map(|_| ())
            },
            move |app, ctx, r| {
                let gh = &mut app.git.github;
                match r {
                    Ok(_) => {
                        let draft = gh.drafts.of(&to);
                        if draft.comment == sent {
                            draft.comment.clear();
                        }
                        gh.drafts.save();
                        gh.detail(to).conversation.want = true;
                        app.notify(ctx, crate::said!("{site}: comment added"));
                    }
                    Err(e) => gh.error = Some(e),
                }
            },
        );
    }

    /// Posts a comment on a line, or an answer to one, at once.
    fn post_line_comment(&mut self, ctx: &egui::Context, c: &Composer, sha: &str) {
        let (repo, n, _) = c.key.clone();
        let site = repo.forge().name();
        if repo.forge() == Forge::GitLab {
            self.post_line_comment_gitlab(ctx, c);
            return;
        }
        let (path, body) = match c.reply_to {
            Some(id) => (
                format!("pulls/{n}/comments/{id}/replies"),
                serde_json::json!({ "body": c.text.trim() }),
            ),
            None => {
                let mut b = drafts::LineDraft::from_composer(c, "").json();
                b["commit_id"] = sha.into();
                (format!("pulls/{n}/comments"), b)
            }
        };
        let sent = c.clone();
        self.ask(
            ctx,
            sending(&c.key),
            &repo.host.clone(),
            move |c| c.post(&api::path(&repo, &path), &body).map(|_| ()),
            move |app, ctx, r| line_comment_posted(app, ctx, sent, site, r),
        );
    }

    fn post_line_comment_gitlab(&mut self, ctx: &egui::Context, c: &Composer) {
        let (repo, n, _) = c.key.clone();
        let site = repo.forge().name();
        let d = self.detail(c.key.clone());
        let discussion = d
            .line_comments
            .ok()
            .and_then(|l| l.iter().find(|l| Some(l.id) == c.reply_to))
            .map(|l| l.discussion.clone());
        let Some(files) = d.files.ok().cloned() else {
            return;
        };
        let line = drafts::LineDraft::from_composer(c, "");
        let sent = c.clone();
        let answers = c.reply_to.is_some();
        self.ask(
            ctx,
            sending(&c.key),
            &repo.host.clone(),
            move |c| match discussion {
                Some(d) => gitlab::reply(c, &repo, n, &d, &line.body),
                None if answers => Err("GitLab: the comment you answer is gone.".into()),
                None => gitlab::comment_on_line(c, &repo, n, &line, &files),
            },
            move |app, ctx, r| line_comment_posted(app, ctx, sent, site, r),
        );
    }

    /// Submits the review: its comments on lines, its text and verdict.
    fn submit_review(&mut self, ctx: &egui::Context, key: &Key, sha: &str, event: &'static str) {
        let (repo, n, _) = key.clone();
        let sent = self.drafts.of(key).clone();
        if repo.forge() == Forge::GitLab {
            let Some(files) = self.detail(key.clone()).files.ok().cloned() else {
                return;
            };
            let (me, draft, to) = (self.me(&repo.host), sent.clone(), key.clone());
            self.ask(
                ctx,
                sending(key),
                &repo.host.clone(),
                move |c| Ok(gitlab::submit(c, &repo, n, &me, &draft, &files, event)),
                move |app, ctx, r| {
                    let r = r.unwrap_or_default();
                    review_sent(app, ctx, to, &sent, r);
                },
            );
            return;
        }
        let body = sent.review_json(sha, event);
        let to = key.clone();
        self.ask(
            ctx,
            sending(key),
            &repo.host.clone(),
            move |c| c.post(&api::path(&repo, &format!("pulls/{n}/reviews")), &body),
            move |app, ctx, r| {
                // GitHub takes all of a review or nothing
                let done = gitlab::Submitted {
                    lines: r.is_ok(),
                    summary: r.is_ok(),
                    error: r.err(),
                };
                review_sent(app, ctx, to, &sent, done);
            },
        );
    }

    /// Creates an issue, or (with `pull`) pushes the branch and opens a
    /// pull request.
    fn create(&mut self, ctx: &egui::Context, repo: &Repo, pull: Option<NewPull>) {
        let form = if pull.is_some() {
            &self.pull_form
        } else {
            &self.issue_form
        };
        let mut body = serde_json::json!({
            "title": form.title.trim(),
            "body": form.body,
        });
        let is_pull = pull.is_some();
        if let Some(p) = &pull {
            body["base"] = form.base.clone().into();
            body["draft"] = form.draft.into();
            body["head"] = p.head(repo).into();
        }
        let (title, text) = (form.title.trim().to_string(), form.body.clone());
        let (base, draft) = (form.base.clone(), form.draft);
        let (r, to) = (repo.clone(), repo.clone());
        self.ask(
            ctx,
            "create".to_string(),
            &repo.host,
            move |c| {
                if let Some(p) = &pull {
                    local::push(&p.root, &p.remote.name, &p.branch)
                        .map_err(|e| format!("The branch could not be pushed:\n{e}"))?;
                }
                if r.forge() == Forge::GitLab {
                    return match &pull {
                        Some(p) => {
                            let from = &p.remote.repo;
                            gitlab::create_pull(c, &r, from, &p.branch, &base, &title, &text, draft)
                        }
                        None => gitlab::create_issue(c, &r, &title, &text),
                    };
                }
                let v = c.post(
                    &api::path(&r, if is_pull { "pulls" } else { "issues" }),
                    &body,
                )?;
                v["number"]
                    .as_u64()
                    .ok_or_else(|| "GitHub answered without its number.".to_string())
            },
            move |app, ctx, r| {
                // the branch may have been pushed even if the rest failed
                app.git.polled.clear();
                let gh = &mut app.git.github;
                match r {
                    Ok(n) => {
                        let form = if is_pull {
                            &mut gh.pull_form
                        } else {
                            &mut gh.issue_form
                        };
                        *form = Form::default();
                        gh.lists.retain(|(r, _), _| *r != to);
                        gh.view = View::Item(if is_pull { Kind::Pulls } else { Kind::Issues }, n);
                        let forge = to.forge();
                        let what = if is_pull { forge.pull() } else { "issue" };
                        let (site, sign) = (forge.name(), forge.sign(is_pull));
                        app.notify(ctx, format!("{site}: {what} {sign}{n} created"));
                    }
                    Err(e) => gh.error = Some(e),
                }
            },
        );
    }

    /// Fills in the new pull request's title and text from its commits.
    fn propose(&mut self, ctx: &egui::Context, root: &Path, branch: &str, base: Option<String>) {
        let (root, branch) = (root.to_path_buf(), branch.to_string());
        self.spawn(ctx, format!("propose {branch}"), move || {
            let (title, body) = local::proposal(&root, &branch, base.as_deref());
            Box::new(move |app, _| {
                let form = &mut app.git.github.pull_form;
                let current = form
                    .made_for
                    .as_ref()
                    .is_some_and(|(r, b, _)| *r == root && *b == branch);
                if current && !form.touched {
                    form.title = title;
                    form.body = body;
                }
            })
        });
    }

    /// Finds the pull request of the checked-out branch and shows it.
    /// `from` is the repository the branch is pushed to.
    fn find_of_branch(&mut self, ctx: &egui::Context, repo: &Repo, from: &Repo, branch: &str) {
        let forge = repo.forge();
        // checked out from a fork: the number is in the name
        if let Some(n) = branch
            .strip_prefix(forge.branch_prefix())
            .and_then(|n| n.parse().ok())
        {
            self.view = View::Item(Kind::Pulls, n);
            return;
        }
        let path = api::path(
            repo,
            &format!(
                "pulls?state=all&per_page=1&head={}",
                api::encode(&format!("{}:{branch}", from.owner))
            ),
        );
        let branch = branch.to_string();
        let (of, r, from) = (branch.clone(), repo.clone(), from.clone());
        self.ask(
            ctx,
            "of branch".to_string(),
            &repo.host,
            move |c| match forge {
                Forge::GitHub => Ok(c.get(&path)?[0]["number"].as_u64()),
                Forge::GitLab => gitlab::of_branch(c, &r, &from, &of),
            },
            move |app, ctx, r| {
                let gh = &mut app.git.github;
                match r {
                    Ok(Some(n)) => gh.view = View::Item(Kind::Pulls, n),
                    Ok(None) => {
                        gh.view = View::NewPull;
                        app.notify(
                            ctx,
                            crate::said!("{}: {branch} has no {} yet", forge.name(), forge.pull()),
                        );
                    }
                    Err(e) => gh.error = Some(e),
                }
            },
        );
    }
}

/// The job that sends something about a pull request or issue: one at a
/// time, so that nothing is sent twice.
fn sending(key: &Key) -> String {
    let sign = key.0.forge().sign(key.2 == Kind::Pulls);
    format!("send {} {sign}{}", key.0.web(), key.1)
}

/// The checks of a commit on GitHub: check runs, and the older statuses.
fn github_checks(c: &Client, repo: &Repo, sha: &str) -> Result<Vec<Check>, String> {
    let sha = api::encode(sha);
    let list = |rest: &str, key| {
        let path = api::path(repo, &format!("commits/{sha}/{rest}"));
        c.all(&path, Some(key), 5)
    };
    // a token may be allowed to read only one of the two
    let (runs, statuses) = match (list("check-runs", "check_runs"), list("status", "statuses")) {
        (Err(e), Err(_)) => return Err(e),
        (Err(e), Ok(s)) if s.is_empty() => return Err(e),
        (a, b) => (a.unwrap_or_default(), b.unwrap_or_default()),
    };
    Ok(runs
        .iter()
        .map(model::check_run)
        .chain(statuses.iter().map(model::commit_status))
        .collect())
}

/// A comment on a line was sent, or not.
fn line_comment_posted(
    app: &mut App,
    ctx: &egui::Context,
    sent: Composer,
    site: &str,
    r: Result<(), String>,
) {
    let gh = &mut app.git.github;
    match r {
        Ok(()) => {
            if gh.composer.as_ref().is_some_and(|c| c.text == sent.text) {
                gh.composer = None;
            }
            gh.detail(sent.key).line_comments.want = true;
            app.notify(ctx, crate::said!("{site}: comment added"));
        }
        Err(e) => gh.error = Some(e),
    }
}

/// A review was sent, or some of it.
fn review_sent(
    app: &mut App,
    ctx: &egui::Context,
    to: Key,
    sent: &drafts::Draft,
    done: gitlab::Submitted,
) {
    let site = to.0.forge().name();
    let gh = &mut app.git.github;
    // what was written while it was sent stays
    let draft = gh.drafts.of(&to);
    if done.lines {
        draft.lines.retain(|l| !sent.lines.contains(l));
    }
    if done.summary && draft.summary == sent.summary {
        draft.summary.clear();
    }
    gh.drafts.save();
    if done.lines {
        gh.detail(to).refresh();
    }
    match done.error {
        Some(e) => gh.error = Some(e),
        None => app.notify(ctx, crate::said!("{site}: review submitted")),
    }
}

/// Where a new pull request comes from.
struct NewPull {
    root: PathBuf,
    remote: local::Remote,
    branch: String,
}

impl NewPull {
    /// The branch as the API names it: with its owner when it is in a fork.
    fn head(&self, target: &Repo) -> String {
        if self.remote.repo.same(target) {
            self.branch.clone()
        } else {
            format!("{}:{}", self.remote.repo.owner, self.branch)
        }
    }
}

/// Checks out pull request `item`, on a thread of git's own; the Git
/// Panel shows how it went too.
fn check_out(app: &mut App, ctx: &egui::Context, root: &Path, repo: &Repo, n: u64, pull: &Pull) {
    let remote = app
        .git
        .github
        .remotes
        .get(root)
        .and_then(|l| l.iter().find(|r| r.repo.same(repo)))
        .map(|r| r.name.clone());
    let own = pull
        .head_repo
        .as_deref()
        .is_some_and(|h| h.eq_ignore_ascii_case(&repo.full_name()));
    let branch = own.then(|| pull.head_ref.clone());
    let (source, is_remote) = match remote {
        Some(r) => (r, true),
        None => (format!("{}.git", repo.web()), false),
    };
    let forge = repo.forge();
    let root = root.to_path_buf();
    let key = format!("check out {}", root.display());
    if app.git.github.running(&key) {
        return;
    }
    app.git.busy += 1;
    let pending = app.git.journals.get(&root).and_then(|j| j.pending.clone());
    app.git.github.spawn(ctx, key, move || {
        // Git > Undo goes back to what was checked out before
        let how = Some(super::undo::How::Switch);
        let (result, note) = super::undo::tracked(&root, "Check out", &[], how, pending, || {
            local::check_out(&root, forge, &source, is_remote, n, branch.as_deref())
        });
        Box::new(move |app, ctx| {
            let text = match &result {
                Ok(done) => crate::said!("Git: {done}"),
                Err(e) => {
                    app.git.github.error =
                        Some(format!("The {} was not checked out:\n{e}", forge.pull()));
                    crate::native_lang::ui("Check out failed").into_owned()
                }
            };
            super::take_reply(
                app,
                ctx,
                super::Reply::Done {
                    root,
                    title: crate::native_lang::ui("Check out").into_owned(),
                    result,
                    show: super::Show::Notify,
                    note: Box::new(note),
                    open: None,
                    job: None,
                },
            );
            app.notify(ctx, text);
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> Repo {
        Repo::from_full_name("github.com", "a/b").unwrap()
    }

    #[test]
    fn lists_and_searches() {
        let mut f = Filter::default();
        assert_eq!(
            f.path(&repo(), "ada", 2),
            (
                "repos/a/b/pulls?state=open&per_page=50&page=2".to_string(),
                false
            )
        );
        f.kind = Kind::Issues;
        f.whose = Whose::Assigned;
        f.text = " crash ".into();
        let (path, search) = f.path(&repo(), "ada", 1);
        assert!(search);
        assert_eq!(
            path,
            "search/issues?q=repo%3Aa%2Fb%20is%3Aissue%20is%3Aopen%20assignee%3A%40me%20crash&sort=created&per_page=50&page=1"
        );
        // the plain lists do not tell merged from closed
        f = Filter {
            which: Which::Merged,
            ..Filter::default()
        };
        let (path, search) = f.path(&repo(), "ada", 1);
        assert!(search && path.contains("is%3Apr%20is%3Amerged"));
    }

    #[test]
    fn a_failed_refresh_keeps_what_is_there() {
        let mut s = Slot::default();
        s.set(Ok(1));
        s.set(Err("offline".into()));
        assert_eq!(s.ok(), Some(&1));
        s.set(Ok(2));
        assert_eq!(s.ok(), Some(&2));
    }

    #[test]
    fn the_head_of_a_new_pull_request() {
        let mut p = NewPull {
            root: PathBuf::new(),
            remote: local::Remote {
                name: "origin".into(),
                repo: repo(),
            },
            branch: "x".into(),
        };
        assert_eq!(p.head(&repo()), "x");
        p.remote.repo.owner = "me".into();
        assert_eq!(p.head(&repo()), "me:x");
    }
}
