//! The "..." menu of the Git Panel: the commands of VS Code's Source
//! Control, which the command palette has as "Git: ...".

#[cfg(not(target_arch = "wasm32"))]
pub(super) use native::{
    auto_fetch, checkout, cloned, delete_remote_branch, failed, menu_ui, merge_from,
    new_branch_from, perform, publish, rebase_on, sync, view_stash, FETCH_ALL, STASH_ALL,
};
#[cfg(not(target_arch = "wasm32"))]
pub use native::{handles, palette_entries, run};

#[cfg(target_arch = "wasm32")]
pub fn handles(_id: i32) -> bool {
    false
}

#[cfg(target_arch = "wasm32")]
pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    std::iter::empty()
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::super::choose::{Check, Input, Question, Source, Then};
    use super::super::commit::{self, Commit, Scope};
    use super::super::ops::{Ask, Dialog, Job, NewBranch, NewClone, Step};
    use super::super::prefs::{After, Group, SortBy};
    use super::super::versions::{self, At, Rev};
    use super::super::{self as git, scm, stash, PanelActs, Reply, Show};
    use crate::app::App;
    use crate::scroll_menu::UiExt as _;
    use egui::{Button, Context, Ui};
    use std::path::{Path, PathBuf};

    const FIRST: i32 = 919_000;
    /// 18 of them: what is committed, whether the last commit is amended or
    /// the new one signed off, and without its hooks.
    const COMMIT: i32 = FIRST;
    const COMMIT_EMPTY: i32 = 919_018;
    const COMMIT_EMPTY_UNCHECKED: i32 = 919_019;
    const COMMIT_PUSH: i32 = 919_020;
    const COMMIT_SYNC: i32 = 919_021;
    const TAKE_BACK: i32 = 919_022;
    const ABORT_REBASE: i32 = 919_023;
    const ABORT_MERGE: i32 = 919_024;
    const ABORT_PICK: i32 = 919_025;
    const STAGE_ALL: i32 = 919_026;
    const UNSTAGE_ALL: i32 = 919_027;
    const DISCARD_ALL: i32 = 919_028;
    const OPEN_CHANGES: i32 = 919_029;
    const OPEN_STAGED: i32 = 919_030;
    const SYNC: i32 = 919_031;
    const SYNC_REBASE: i32 = 919_032;
    const PULL_REBASE: i32 = 919_033;
    const PULL_FROM: i32 = 919_034;
    const PUSH_TO: i32 = 919_035;
    const PUSH_TO_FORCE: i32 = 919_036;
    const PUSH_TAGS: i32 = 919_037;
    const FETCH: i32 = 919_038;
    const FETCH_PRUNE: i32 = 919_039;
    pub(in super::super) const FETCH_ALL: i32 = 919_040;
    const MERGE: i32 = 919_041;
    const REBASE: i32 = 919_042;
    const CREATE_BRANCH: i32 = 919_043;
    const CREATE_BRANCH_FROM: i32 = 919_044;
    const RENAME_BRANCH: i32 = 919_045;
    const DELETE_BRANCH: i32 = 919_046;
    const DELETE_REMOTE_BRANCH: i32 = 919_047;
    const PUBLISH: i32 = 919_048;
    const ADD_REMOTE: i32 = 919_049;
    const REMOVE_REMOTE: i32 = 919_050;
    const STASH: i32 = 919_051;
    pub(in super::super) const STASH_ALL: i32 = 919_052;
    const STASH_STAGED: i32 = 919_053;
    const APPLY_LATEST: i32 = 919_054;
    const APPLY: i32 = 919_055;
    const POP: i32 = 919_056;
    const DROP: i32 = 919_057;
    const DROP_ALL: i32 = 919_058;
    const VIEW_STASH: i32 = 919_059;
    const DELETE_TAG: i32 = 919_060;
    const DELETE_REMOTE_TAG: i32 = 919_061;
    const OPEN_WORKTREE: i32 = 919_062;
    const OPEN_WORKTREE_WINDOW: i32 = 919_063;
    const DELETE_WORKTREE: i32 = 919_064;
    const CLONE: i32 = 919_065;
    const CHECKOUT: i32 = 919_066;
    const CHECKOUT_DETACHED: i32 = 919_067;
    const CHERRY_PICK: i32 = 919_068;
    const OUTPUT: i32 = 919_069;
    const SETTINGS: i32 = 919_070;
    const FILE_CHANGES: i32 = 919_071;
    const FILE_HEAD: i32 = 919_072;
    const FILE_COMPARE: i32 = 919_073;
    const LAST: i32 = FILE_COMPARE;

    enum Entry {
        Do(&'static str, i32),
        /// Shown where commits without their hooks are allowed.
        Unchecked(&'static str, i32),
        Line,
    }
    use Entry::{Do, Line, Unchecked};

    const COMMITS: &[Entry] = &[
        Do("Commit", COMMIT),
        Do("Commit Staged", COMMIT + 6),
        Do("Commit All", COMMIT + 12),
        Do("Commit Empty", COMMIT_EMPTY),
        Do("Undo Last Commit", TAKE_BACK),
        Do("Abort Rebase", ABORT_REBASE),
        Line,
        Unchecked("Commit (No Verify)", COMMIT + 1),
        Unchecked("Commit Staged (No Verify)", COMMIT + 7),
        Unchecked("Commit All (No Verify)", COMMIT + 13),
        Unchecked("Commit Empty (No Verify)", COMMIT_EMPTY_UNCHECKED),
        Do("Commit (Amend)", COMMIT + 2),
        Do("Commit Staged (Amend)", COMMIT + 8),
        Do("Commit All (Amend)", COMMIT + 14),
        Line,
        Unchecked("Commit (Amend, No Verify)", COMMIT + 3),
        Unchecked("Commit Staged (Amend, No Verify)", COMMIT + 9),
        Unchecked("Commit All (Amend, No Verify)", COMMIT + 15),
        Do("Commit (Signed Off)", COMMIT + 4),
        Do("Commit Staged (Signed Off)", COMMIT + 10),
        Do("Commit All (Signed Off)", COMMIT + 16),
        Unchecked("Commit (Signed Off, No Verify)", COMMIT + 5),
        Unchecked("Commit Staged (Signed Off, No Verify)", COMMIT + 11),
        Unchecked("Commit All (Signed Off, No Verify)", COMMIT + 17),
    ];
    const CHANGES: &[Entry] = &[
        Do("Stage All Changes", STAGE_ALL),
        Do("Unstage All Changes", UNSTAGE_ALL),
        Do("Discard All Changes", DISCARD_ALL),
        Line,
        Do("Open Changes", OPEN_CHANGES),
        Do("Open Staged Changes", OPEN_STAGED),
    ];
    const PULL_PUSH: &[Entry] = &[
        Do("Sync", SYNC),
        Do("Sync (Rebase)", SYNC_REBASE),
        Line,
        Do("Pull", git::CMD_GIT_PULL),
        Do("Pull (Rebase)", PULL_REBASE),
        Do("Pull from...", PULL_FROM),
        Line,
        Do("Push", git::CMD_GIT_PUSH),
        Do("Push (Force)...", git::CMD_GIT_FORCE_PUSH),
        Do("Push to...", PUSH_TO),
        Do("Push to... (Force)", PUSH_TO_FORCE),
        Line,
        Do("Fetch", FETCH),
        Do("Fetch (Prune)", FETCH_PRUNE),
        Do("Fetch From All Remotes", FETCH_ALL),
    ];
    const BRANCH: &[Entry] = &[
        Do("Merge...", MERGE),
        Do("Rebase Branch...", REBASE),
        Do("Interactive Rebase...", git::CMD_GIT_REBASE),
        Do("Abort Merge", ABORT_MERGE),
        Line,
        Do("Create Branch...", CREATE_BRANCH),
        Do("Create Branch From...", CREATE_BRANCH_FROM),
        Line,
        Do("Rename Branch...", RENAME_BRANCH),
        Do("Delete Branch...", DELETE_BRANCH),
        Do("Delete Remote Branch...", DELETE_REMOTE_BRANCH),
        Line,
        Do("Publish Branch...", PUBLISH),
        Line,
        Do("Cherry Pick...", CHERRY_PICK),
        Do("Abort Cherry Pick", ABORT_PICK),
        Do("Reset to Previous Commit...", git::CMD_GIT_RESET),
    ];
    const REMOTE: &[Entry] = &[
        Do("Add Remote...", ADD_REMOTE),
        Do("Remove Remote...", REMOVE_REMOTE),
    ];
    const STASHES: &[Entry] = &[
        Do("Stash", STASH),
        Do("Stash (Include Untracked)", STASH_ALL),
        Do("Stash Staged", STASH_STAGED),
        Line,
        Do("Apply Latest Stash", APPLY_LATEST),
        Do("Apply Stash...", APPLY),
        Line,
        Do("Pop Latest Stash", git::CMD_GIT_STASH_POP),
        Do("Pop Stash...", POP),
        Line,
        Do("Drop Stash...", DROP),
        Do("Drop All Stashes...", DROP_ALL),
        Line,
        Do("View Stash...", VIEW_STASH),
    ];
    const TAGS: &[Entry] = &[
        Do("Create Tag...", git::CMD_GIT_NEW_TAG),
        Do("Delete Tag...", DELETE_TAG),
        Do("Delete Remote Tag...", DELETE_REMOTE_TAG),
        Line,
        Do("Push Tags", PUSH_TAGS),
    ];
    const WORKTREES: &[Entry] = &[
        Do("Open Worktree...", OPEN_WORKTREE),
        Do("Open Worktree in New Window...", OPEN_WORKTREE_WINDOW),
        Line,
        Do("Create Worktree...", git::CMD_GIT_NEW_WORKTREE),
        Do("Delete Worktree...", DELETE_WORKTREE),
    ];
    const MENUS: [(&str, &[Entry]); 8] = [
        ("Commit", COMMITS),
        ("Changes", CHANGES),
        ("Pull, Push", PULL_PUSH),
        ("Branch", BRANCH),
        ("Remote", REMOTE),
        ("Stash", STASHES),
        ("Tags", TAGS),
        ("Worktrees", WORKTREES),
    ];
    /// Those of no submenu.
    const OTHERS: &[Entry] = &[
        Do("Clone...", CLONE),
        Do("Checkout to...", CHECKOUT),
        Do("Checkout to (Detached)...", CHECKOUT_DETACHED),
        Do("Show Git Output", OUTPUT),
        Do("Git Settings...", SETTINGS),
        Do("Commit & Push", COMMIT_PUSH),
        Do("Commit & Sync", COMMIT_SYNC),
        Do("Open Changes of Current File", FILE_CHANGES),
        Do("Open Current File (HEAD)", FILE_HEAD),
        Do("Compare Current File with a Version...", FILE_COMPARE),
    ];

    pub fn handles(id: i32) -> bool {
        (FIRST..=LAST).contains(&id)
    }

    pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
        let menus = MENUS.iter().flat_map(|(_, list)| list.iter());
        menus.chain(OTHERS).filter_map(|e| match e {
            Do(label, id) | Unchecked(label, id) if handles(*id) => {
                Some((format!("Git: {label}"), *id))
            }
            _ => None,
        })
    }

    /// Whether a command can do something now.
    fn enabled(app: &App, root: &Path, id: i32) -> bool {
        let status = app.git.repos.get(root);
        let under_way = status.and_then(|s| s.operation);
        match id {
            ABORT_REBASE => under_way == Some("rebase"),
            ABORT_MERGE => under_way == Some("merge"),
            ABORT_PICK => under_way == Some("cherry-pick"),
            SYNC_REBASE | REBASE | MERGE | CHERRY_PICK => under_way.is_none(),
            _ => true,
        }
    }

    /// The menu: its commands are carried out in the panel's repository.
    pub(in super::super) fn menu_ui(app: &mut App, ui: &mut Ui, root: &Path, act: &mut PanelActs) {
        let entry = |app: &App, ui: &mut Ui, label: &'static str, id: i32, act: &mut PanelActs| {
            if ui
                .add_enabled(enabled(app, root, id), Button::new(label))
                .clicked()
            {
                act.then(move |app, ctx, root| perform(app, ctx, root, id));
                ui.close();
            }
        };
        ui.scroll_menu_button("View & Sort", |ui| view_ui(app, ui));
        ui.separator();
        for (label, id) in [
            ("Pull", git::CMD_GIT_PULL),
            ("Push", git::CMD_GIT_PUSH),
            ("Clone...", CLONE),
            ("Checkout to...", CHECKOUT),
            ("Fetch", FETCH),
        ] {
            entry(app, ui, label, id, act);
        }
        ui.separator();
        for (label, list) in MENUS {
            ui.scroll_menu_button(label, |ui| {
                let mut line = false;
                for e in list {
                    let (label, id) = match e {
                        Line => {
                            line = true;
                            continue;
                        }
                        Unchecked(..) if !app.git.prefs.allow_no_verify => continue,
                        Do(label, id) | Unchecked(label, id) => (*label, *id),
                    };
                    if std::mem::take(&mut line) {
                        ui.separator();
                    }
                    entry(app, ui, label, id, act);
                }
            });
        }
        ui.separator();
        let last = app.git.journals.get(root).and_then(|j| j.entries.last());
        let undo = ui.add_enabled(last.is_some(), Button::new("Undo Last Git Action..."));
        let undo = match last {
            Some(e) => undo.on_hover_text(crate::said!("Undo the last action: {}", e.title)),
            None => undo.on_disabled_hover_text("No git action to undo yet"),
        };
        if undo.clicked() {
            act.dialog = Some(Dialog::Undo);
            ui.close();
        }
        entry(app, ui, "Show Git Output", OUTPUT, act);
        entry(app, ui, "Git Settings...", SETTINGS, act);
    }

    fn view_ui(app: &mut App, ui: &mut Ui) {
        let p = &mut app.git.prefs;
        let old = p.clone();
        for (label, closed) in [
            ("Repositories", &mut p.repositories_closed),
            ("Changes", &mut p.changes_closed),
            ("Graph", &mut p.graph_closed),
        ] {
            let mut on = !*closed;
            ui.checkbox(&mut on, label);
            *closed = !on;
        }
        ui.separator();
        ui.radio_value(&mut p.tree, false, "View as List");
        ui.radio_value(&mut p.tree, true, "View as Tree");
        ui.separator();
        for (by, label) in [
            (SortBy::Name, "Sort Changes by Name"),
            (SortBy::Path, "Sort Changes by Path"),
            (SortBy::Status, "Sort Changes by Status"),
        ] {
            ui.add_enabled_ui(!p.tree, |ui| ui.radio_value(&mut p.sort, by, label));
        }
        if *p != old {
            app.git.lines_rev += 1;
        }
    }

    /// A command of the palette.
    pub fn run(app: &mut App, ctx: &Context, id: i32) {
        if matches!(id, FILE_CHANGES | FILE_HEAD | FILE_COMPARE) {
            file_command(app, ctx, id);
            return;
        }
        let root = if app.panels.is_open(crate::panels::Panel::Git) {
            git::shown_root(app)
        } else {
            git::current_root(app)
        };
        match root {
            Some(root) => perform(app, ctx, &root, id),
            // these need none
            None if matches!(id, CLONE | SETTINGS | OUTPUT) => {
                let none = home();
                perform(app, ctx, &none, id);
            }
            None => app.notify(ctx, git::why_none(app)),
        }
    }

    fn home() -> PathBuf {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        home.map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
    }

    /// The commands about the document.
    fn file_command(app: &mut App, ctx: &Context, id: i32) {
        let path = app.tab().doc.path.clone();
        let file = path.and_then(|p| {
            let root = app.git.root_of(&p)?.to_path_buf();
            let rel = git::relative(&root, &p)?;
            Some((root, rel))
        });
        let Some((root, rel)) = file else {
            app.notify(ctx, git::why_none(app));
            return;
        };
        match id {
            FILE_CHANGES => {
                let (left, right) = (At::new(Rev::Index, &rel), At::new(Rev::WorkTree, &rel));
                versions::open(app, ctx, &root, left, right);
            }
            FILE_HEAD => versions::show(app, ctx, &root, At::new(Rev::head(), &rel)),
            _ => {
                let then = Then::new(move |app, ctx, root, value| {
                    let left = At::new(Rev::Commit(value.to_string()), &rel);
                    versions::open(app, ctx, root, left, At::new(Rev::WorkTree, &rel));
                });
                list(app, ctx, &root, "Compare with", Source::EVERYTHING, then);
            }
        }
    }

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|w| w.to_string()).collect()
    }

    fn job(app: &mut App, ctx: &Context, root: &Path, title: &'static str, args: &[&str]) {
        app.git.start(ctx, root, Job::Run(title, words(args)));
    }

    /// Asks for one of a list.
    fn list(
        app: &mut App,
        ctx: &Context,
        root: &Path,
        title: &'static str,
        source: Source,
        then: Then,
    ) {
        let (hint, empty) = match source {
            Source::Refs { .. } => ("Find a branch or tag", "There is nothing to pick from"),
            Source::Remotes | Source::Remote => ("Find a remote", "The repository has no remote"),
            Source::Stashes => ("Find a stash", "There are no stashes"),
            Source::RemoteTags => ("Find a tag", "The remote has no tags"),
            Source::Worktrees { .. } => ("Find a worktree", "There are no other worktrees"),
        };
        let ask = Ask::List {
            title,
            hint,
            source,
            by_name: app.git.prefs.branches_by_name,
            empty,
            then,
        };
        app.git.ask_dialog(ctx, root, ask);
    }

    /// The branch checked out.
    fn branch(app: &mut App, ctx: &Context, root: &Path) -> Option<String> {
        let b = app.git.repos.get(root).map(|s| s.branch.clone());
        let b = b.filter(|b| b != "(detached)");
        if b.is_none() {
            app.notify(ctx, "Git: no branch is checked out");
        }
        b
    }

    fn confirm(
        title: &'static str,
        text: String,
        warning: Option<String>,
        button: &'static str,
        then: impl Fn(&mut App, &Context, &Path) + Send + Sync + 'static,
    ) -> Dialog {
        Dialog::Question(Question {
            title,
            text,
            choices: vec![(
                button,
                warning.is_some(),
                Then::new(move |app, ctx, root, _| then(app, ctx, root)),
            )],
            warning,
        })
    }

    const REMOTE_BRANCHES: Source = Source::Refs {
        local: false,
        remote: true,
        tags: false,
        current: true,
    };

    /// Carries out a command in repository `root`.
    pub(in super::super) fn perform(app: &mut App, ctx: &Context, root: &Path, id: i32) {
        if (COMMIT..COMMIT + 18).contains(&id) {
            let n = id - COMMIT;
            let c = Commit {
                scope: [Scope::Auto, Scope::Staged, Scope::All][(n / 6) as usize],
                amend: n % 6 / 2 == 1,
                sign_off: n % 6 / 2 == 2,
                no_verify: n % 2 == 1,
                ..Commit::default()
            };
            commit::go(app, ctx, root, c);
            return;
        }
        match id {
            COMMIT_EMPTY | COMMIT_EMPTY_UNCHECKED => {
                let c = Commit {
                    empty: true,
                    no_verify: id == COMMIT_EMPTY_UNCHECKED,
                    ..Commit::default()
                };
                commit::go(app, ctx, root, c);
            }
            COMMIT_PUSH | COMMIT_SYNC => {
                let after = if id == COMMIT_PUSH {
                    After::Push
                } else {
                    After::Sync
                };
                let c = Commit {
                    after: Some(after),
                    ..Commit::default()
                };
                commit::go(app, ctx, root, c);
            }
            TAKE_BACK => commit::take_back(app, ctx, root),
            ABORT_REBASE => abort(app, root, "rebase"),
            ABORT_MERGE => abort(app, root, "merge"),
            ABORT_PICK => abort(app, root, "cherry-pick"),
            STAGE_ALL => job(app, ctx, root, "Stage", &["add", "-A", "--", ":/"]),
            UNSTAGE_ALL => job(app, ctx, root, "Unstage", &["reset", "-q"]),
            DISCARD_ALL => scm::discard_all(app, ctx, root, &[Group::Changes, Group::Untracked]),
            OPEN_CHANGES | OPEN_STAGED => {
                let mut args = words(&["diff", "--no-color", "--no-ext-diff"]);
                let name = if id == OPEN_STAGED {
                    args.push("--cached".into());
                    "staged.diff"
                } else {
                    "changes.diff"
                };
                let show = Show::Tab(name.into(), Some("diff"));
                app.git.command(ctx, root, "Open Changes", args, show);
            }
            SYNC => sync(app, ctx, root, app.git.prefs.rebase_when_sync),
            SYNC_REBASE => sync(app, ctx, root, true),
            PULL_REBASE => {
                let autostash = app.git.prefs.auto_stash;
                let pull = Step::Pull {
                    rebase: true,
                    autostash,
                };
                app.git.start(ctx, root, Job::Steps("Pull", vec![pull]));
            }
            PULL_FROM => {
                let then = Then::new(|app, ctx, root, value| {
                    if let Some((remote, branch)) = remote_branch(value) {
                        job(app, ctx, root, "Pull", &["pull", remote, branch]);
                    }
                });
                list(app, ctx, root, "Pull from", REMOTE_BRANCHES, then);
            }
            PUSH_TO | PUSH_TO_FORCE => push_to(app, ctx, root, id == PUSH_TO_FORCE),
            PUSH_TAGS => job(app, ctx, root, "Push Tags", &["push", "--tags"]),
            FETCH if app.git.prefs.prune_on_fetch => {
                job(app, ctx, root, "Fetch", &["fetch", "--prune"])
            }
            FETCH => job(app, ctx, root, "Fetch", &["fetch"]),
            FETCH_PRUNE => job(app, ctx, root, "Fetch", &["fetch", "--prune"]),
            FETCH_ALL if app.git.prefs.prune_on_fetch => {
                job(app, ctx, root, "Fetch", &["fetch", "--all", "--prune"])
            }
            FETCH_ALL => job(app, ctx, root, "Fetch", &["fetch", "--all"]),
            MERGE => list(
                app,
                ctx,
                root,
                "Merge",
                other_refs(),
                Then::new(|app, ctx, root, value| merge_from(app, ctx, root, value)),
            ),
            REBASE => list(
                app,
                ctx,
                root,
                "Rebase Branch",
                other_refs(),
                Then::new(|app, ctx, root, value| rebase_on(app, ctx, root, value)),
            ),
            CREATE_BRANCH => new_branch_from(app, root, "HEAD"),
            CREATE_BRANCH_FROM => list(
                app,
                ctx,
                root,
                "Create Branch From",
                Source::EVERYTHING,
                Then::new(|app, _, root, value| new_branch_from(app, root, value)),
            ),
            RENAME_BRANCH => {
                let Some(name) = branch(app, ctx, root) else {
                    return;
                };
                let input = Input {
                    title: "Rename Branch",
                    label: "Please provide a new branch name",
                    hint: "Branch name",
                    text: name,
                    lines: false,
                    button: "Rename",
                    check: Check::Name,
                    then: Then::new(|app, ctx, root, name| {
                        job(app, ctx, root, "Rename Branch", &["branch", "-m", name]);
                    }),
                };
                app.git.ask_now(root, Dialog::Input(input));
            }
            DELETE_BRANCH => {
                let then = Then::new(|app, ctx, root, name| {
                    let delete = Job::DeleteBranch {
                        name: name.to_string(),
                        force: false,
                    };
                    app.git.start(ctx, root, delete);
                });
                list(app, ctx, root, "Delete Branch", Source::BRANCHES, then);
            }
            DELETE_REMOTE_BRANCH => {
                let then = Then::new(|app, _, root, value| delete_remote_branch(app, root, value));
                let title = "Delete Remote Branch";
                list(app, ctx, root, title, REMOTE_BRANCHES, then);
            }
            PUBLISH => publish(app, ctx, root),
            ADD_REMOTE => add_remote(app, root),
            REMOVE_REMOTE => {
                let then = Then::new(|app, ctx, root, name| {
                    job(app, ctx, root, "Remove Remote", &["remote", "remove", name]);
                });
                list(app, ctx, root, "Remove Remote", Source::Remotes, then);
            }
            STASH => stash(app, ctx, root, false, false),
            STASH_ALL => stash(app, ctx, root, true, false),
            STASH_STAGED => stash(app, ctx, root, false, true),
            APPLY_LATEST => job(app, ctx, root, "Apply stash", &["stash", "apply"]),
            APPLY => {
                let then = Then::new(|app, ctx, root, name| {
                    job(app, ctx, root, "Apply stash", &["stash", "apply", name]);
                });
                list(app, ctx, root, "Apply Stash", Source::Stashes, then);
            }
            POP => {
                let then = Then::new(|app, ctx, root, name| {
                    job(app, ctx, root, "Pop stash", &["stash", "pop", name]);
                });
                list(app, ctx, root, "Pop Stash", Source::Stashes, then);
            }
            DROP => {
                let then = Then::new(|app, ctx, root, name| {
                    job(app, ctx, root, "Drop stash", &["stash", "drop", name]);
                });
                list(app, ctx, root, "Drop Stash", Source::Stashes, then);
            }
            DROP_ALL => {
                let dialog = confirm(
                    "Drop All Stashes",
                    "Are you sure you want to drop ALL stashes?".into(),
                    Some("They will be deleted for good.".into()),
                    "Drop All Stashes",
                    |app, ctx, root| {
                        job(app, ctx, root, "Drop All Stashes", &["stash", "clear"]);
                    },
                );
                app.git.ask_now(root, dialog);
            }
            VIEW_STASH => {
                let then = Then::new(|app, ctx, root, name| view_stash(app, ctx, root, name));
                list(app, ctx, root, "View Stash", Source::Stashes, then);
            }
            DELETE_TAG => {
                const ONLY_TAGS: Source = Source::Refs {
                    local: false,
                    remote: false,
                    tags: true,
                    current: true,
                };
                let then = Then::new(|app, ctx, root, name| {
                    let name = name.strip_prefix("refs/tags/").unwrap_or(name);
                    app.git.start(ctx, root, Job::DeleteTag(name.into()));
                });
                list(app, ctx, root, "Delete Tag", ONLY_TAGS, then);
            }
            DELETE_REMOTE_TAG => {
                let then = Then::new(|app, _, root, value| {
                    let Some((remote, tag)) = value.split_once('\n') else {
                        return;
                    };
                    let args = words(&["push", remote, "--delete", &format!("refs/tags/{tag}")]);
                    let dialog = confirm(
                        "Delete Remote Tag",
                        crate::said!("Delete the tag {tag} on {remote}?"),
                        Some("It is deleted for everyone who uses the remote.".into()),
                        "Delete",
                        move |app, ctx, root| {
                            let job = Job::Run("Delete Remote Tag", args.clone());
                            app.git.start(ctx, root, job);
                        },
                    );
                    app.git.ask_now(root, dialog);
                });
                list(
                    app,
                    ctx,
                    root,
                    "Delete Remote Tag",
                    Source::RemoteTags,
                    then,
                );
            }
            OPEN_WORKTREE | OPEN_WORKTREE_WINDOW => {
                let window = id == OPEN_WORKTREE_WINDOW;
                let then = Then::new(move |app, ctx, _, dir| {
                    if window {
                        crate::multiwindow::open_folder(app, ctx, Path::new(dir));
                    } else {
                        crate::file_finder::add_folder(app, PathBuf::from(dir));
                    }
                });
                let source = Source::Worktrees { local: true };
                list(app, ctx, root, "Open Worktree", source, then);
            }
            DELETE_WORKTREE => {
                let then = Then::new(|app, ctx, root, path| {
                    app.git
                        .ask_dialog(ctx, root, Ask::RemoveWorktree(path.to_string()));
                });
                let source = Source::Worktrees { local: false };
                list(app, ctx, root, "Delete Worktree", source, then);
            }
            CLONE => {
                let into = match git::shown_root(app).as_deref().and_then(Path::parent) {
                    Some(dir) => dir.to_path_buf(),
                    None => home(),
                };
                let new = NewClone {
                    into: into.display().to_string(),
                    ..NewClone::default()
                };
                app.git.ask_now(root, Dialog::Clone(new));
            }
            CHECKOUT | CHECKOUT_DETACHED => {
                let detached = id == CHECKOUT_DETACHED;
                let source = Source::Refs {
                    local: true,
                    remote: true,
                    tags: true,
                    current: detached,
                };
                let then = Then::new(move |app, ctx, root, value| {
                    checkout(app, ctx, root, value, detached);
                });
                list(app, ctx, root, "Checkout to", source, then);
            }
            CHERRY_PICK => {
                let input = Input {
                    title: "Cherry Pick",
                    label: "Please provide the commit hash",
                    hint: "Commit hash",
                    text: String::new(),
                    lines: false,
                    button: "Cherry Pick",
                    check: Check::Name,
                    then: Then::new(|app, ctx, root, oid| {
                        job(app, ctx, root, "Cherry-pick", &["cherry-pick", oid]);
                    }),
                };
                app.git.ask_now(root, Dialog::Input(input));
            }
            OUTPUT => {
                let text = git::scm_log::text();
                let name = crate::native_lang::ui("Git Output").into_owned();
                git::open_text(app, &name, &text, None);
            }
            SETTINGS => app.git.ask_now(root, Dialog::Settings),
            // those the program had before
            _ => git::run(app, ctx, id),
        }
    }

    fn other_refs() -> Source {
        Source::Refs {
            local: true,
            remote: true,
            tags: true,
            current: false,
        }
    }

    /// `refs/remotes/origin/main` as the remote and its branch.
    fn remote_branch(value: &str) -> Option<(&str, &str)> {
        value.strip_prefix("refs/remotes/")?.split_once('/')
    }

    pub(in super::super) fn view_stash(app: &mut App, ctx: &Context, root: &Path, name: &str) {
        let args = [
            "stash",
            "show",
            "--no-color",
            "--no-ext-diff",
            "--stat",
            "--patch",
            name,
        ];
        let show = Show::Tab(format!("{name}.diff"), Some("diff"));
        app.git.command(ctx, root, "Show stash", words(&args), show);
    }

    fn abort(app: &mut App, root: &Path, what: &'static str) {
        let files = app
            .git
            .repos
            .get(root)
            .map_or(0, |s| s.files.iter().filter(|f| f.worktree != '?').count());
        let warning = "The changed files will be set back, with the conflicts you resolved.";
        let dialog = confirm(
            "Abort",
            format!("Stop the {what} and go back to where it started?"),
            (files > 0).then(|| warning.to_string()),
            "Abort",
            move |app, ctx, root| job(app, ctx, root, "Abort", &[what, "--abort"]),
        );
        app.git.ask_now(root, dialog);
    }

    pub(in super::super) fn merge_from(app: &mut App, ctx: &Context, root: &Path, from: &str) {
        job(app, ctx, root, "Merge", &["merge", "--no-edit", from]);
    }

    pub(in super::super) fn rebase_on(app: &mut App, ctx: &Context, root: &Path, onto: &str) {
        job(app, ctx, root, "Rebase", &["rebase", onto]);
    }

    pub(in super::super) fn checkout(
        app: &mut App,
        ctx: &Context,
        root: &Path,
        to: &str,
        detached: bool,
    ) {
        let step = Step::Checkout {
            to: to.to_string(),
            detached,
        };
        app.git.start(ctx, root, Job::Steps("Checkout", vec![step]));
    }

    /// Asks for the name of a branch to make at `from`, and switches to it.
    pub(in super::super) fn new_branch_from(app: &mut App, root: &Path, from: &str) {
        let from = from.to_string();
        let input = Input {
            title: "Create Branch",
            label: "Please provide a new branch name",
            hint: "Branch name",
            text: app.git.prefs.branch_prefix.clone(),
            lines: false,
            button: "Create Branch",
            check: Check::Name,
            then: Then::new(move |app, ctx, root, name| {
                let unborn = (app.git.repos.get(root)).is_some_and(|s| s.oid == "(initial)");
                if unborn {
                    // there is no commit it could be at
                    job(app, ctx, root, "Create branch", &["switch", "-c", name]);
                    return;
                }
                let new = NewBranch {
                    oid: from.clone(),
                    label: String::new(),
                    name: name.to_string(),
                    switch: true,
                };
                app.git.start(ctx, root, Job::Branch(new));
            }),
        };
        app.git.ask_now(root, Dialog::Input(input));
    }

    pub(in super::super) fn delete_remote_branch(app: &mut App, root: &Path, value: &str) {
        let Some((remote, name)) = remote_branch(value) else {
            return;
        };
        let args = words(&["push", remote, "--delete", name]);
        let dialog = confirm(
            "Delete Remote Branch",
            crate::said!("Delete the branch {name} on {remote}?"),
            Some("It is deleted for everyone who uses the remote.".into()),
            "Delete",
            move |app, ctx, root| {
                let job = Job::Run("Delete Remote Branch", args.clone());
                app.git.start(ctx, root, job);
            },
        );
        app.git.ask_now(root, dialog);
    }

    fn push_to(app: &mut App, ctx: &Context, root: &Path, force: bool) {
        let Some(name) = branch(app, ctx, root) else {
            return;
        };
        let then = Then::new(move |app, ctx, root, remote| {
            if !force {
                job(app, ctx, root, "Push", &["push", remote, &name]);
                return;
            }
            let args = words(&["push", "--force-with-lease", remote, &name]);
            let dialog = confirm(
                "Force Push",
                crate::said!("Make {name} on {remote} the same as it is here?"),
                Some("Commits that only the remote has will be removed from it.".into()),
                "Force Push",
                move |app, ctx, root| {
                    app.git
                        .start(ctx, root, Job::Run("Force push", args.clone()));
                },
            );
            app.git.ask_now(root, dialog);
        });
        list(app, ctx, root, "Push to", Source::Remotes, then);
    }

    /// Publish Branch: to the remote, or the one that is picked.
    pub(in super::super) fn publish(app: &mut App, ctx: &Context, root: &Path) {
        let Some(name) = branch(app, ctx, root) else {
            return;
        };
        let then = Then::new(move |app, ctx, root, remote| {
            let args = ["push", "--set-upstream", remote, &name];
            job(app, ctx, root, "Publish Branch", &args);
        });
        list(app, ctx, root, "Publish Branch", Source::Remote, then);
    }

    fn add_remote(app: &mut App, root: &Path) {
        let then = Then::new(|app, ctx, root, url| {
            if url.starts_with('-') || url.contains("::") {
                app.notify(ctx, "Git: not a valid address");
                return;
            }
            let url = url.to_string();
            let input = Input {
                title: "Add Remote",
                label: "Please provide a remote name",
                hint: "Remote name",
                text: "origin".into(),
                lines: false,
                button: "Add Remote",
                check: Check::Name,
                then: Then::new(move |app, ctx, root, name| {
                    let steps = vec![
                        Step::Git(words(&["remote", "add", "--", name, &url])),
                        Step::Git(words(&["fetch", name])),
                    ];
                    app.git.start(ctx, root, Job::Steps("Add Remote", steps));
                }),
            };
            app.git.ask_now(root, Dialog::Input(input));
        });
        let input = Input {
            title: "Add Remote",
            label: "Provide the address of the repository",
            hint: "https://github.com/owner/name.git",
            text: String::new(),
            lines: false,
            button: "Next",
            check: Check::Some,
            then,
        };
        app.git.ask_now(root, Dialog::Input(input));
    }

    fn stash(app: &mut App, ctx: &Context, root: &Path, untracked: bool, staged: bool) {
        let unsaved = commit::unsaved_tabs(app, root);
        if app.git.prefs.ask_unsaved && !staged && !unsaved.is_empty() {
            let go = move |app: &mut App, root: &Path| stash_as(app, root, untracked, staged);
            let question = Question {
                title: "Stash",
                text: "There are unsaved files. Would you like to save them before stashing?"
                    .into(),
                warning: None,
                choices: vec![
                    (
                        "Save All & Stash",
                        false,
                        Then::new(move |app, _, root, _| {
                            commit::save(app, &unsaved);
                            go(app, root);
                        }),
                    ),
                    (
                        "Stash Anyway",
                        false,
                        Then::new(move |app, _, root, _| go(app, root)),
                    ),
                ],
            };
            app.git.ask_now(root, Dialog::Question(question));
            return;
        }
        let _ = ctx;
        stash_as(app, root, untracked, staged);
    }

    /// Asks for a message, and stashes.
    fn stash_as(app: &mut App, root: &Path, untracked: bool, staged: bool) {
        let text = if app.git.prefs.message_for_stash {
            app.git.message.clone()
        } else {
            String::new()
        };
        let input = Input {
            title: "Stash",
            label: "Optionally provide a stash message",
            hint: "Stash message",
            text,
            lines: false,
            button: "Stash",
            check: Check::Any,
            then: Then::new(move |app, ctx, root, message| {
                let args = stash::push_args(message, untracked, staged);
                app.git.start(ctx, root, Job::Run("Stash", args));
            }),
        };
        app.git.ask_now(root, Dialog::Input(input));
    }

    /// Pulls and pushes, after a question the first time.
    pub(in super::super) fn sync(app: &mut App, ctx: &Context, root: &Path, rebase: bool) {
        let Some(status) = app.git.repos.get(root) else {
            return;
        };
        let Some(upstream) = status.upstream.clone() else {
            publish(app, ctx, root);
            return;
        };
        let go = move |app: &mut App, ctx: &Context, root: &Path| {
            let p = &app.git.prefs;
            let steps = vec![
                Step::Pull {
                    rebase,
                    autostash: p.auto_stash,
                },
                Step::Push {
                    tags: p.follow_tags,
                },
            ];
            app.git.start(ctx, root, Job::Steps("Sync", steps));
        };
        if !app.git.prefs.confirm_sync {
            go(app, ctx, root);
            return;
        }
        let question = Question {
            title: "Sync",
            text: crate::said!(
                "This action will pull and push commits from and to \"{upstream}\"."
            ),
            warning: None,
            choices: vec![
                (
                    "OK",
                    false,
                    Then::new(move |app, ctx, root, _| go(app, ctx, root)),
                ),
                (
                    "OK, Don't Show Again",
                    false,
                    Then::new(move |app, ctx, root, _| {
                        app.git.prefs.confirm_sync = false;
                        go(app, ctx, root);
                    }),
                ),
            ],
        };
        app.git.ask_now(root, Dialog::Question(question));
    }

    /// A job failed: asks about what would help, where that is known.
    pub(in super::super) fn failed(app: &mut App, root: &Path, job: Job, error: &str) {
        let again =
            |job: Job| Then::new(move |app, ctx, root, _| app.git.start(ctx, root, job.clone()));
        let steps = |title, steps| again(Job::Steps(title, steps));
        let question = match &job {
            // (git names the option in every language)
            Job::DeleteBranch { name, force: false } if error.contains(" -D ") => Question {
                title: "Delete Branch",
                text: crate::said!("The branch {name} is not fully merged. Delete anyway?"),
                warning: Some("Commits that no other branch has will be lost.".into()),
                choices: vec![(
                    "Delete Branch",
                    true,
                    again(Job::DeleteBranch {
                        name: name.clone(),
                        force: true,
                    }),
                )],
            },
            Job::Steps("Checkout", list) if error.contains("would be overwritten") => {
                let push = Step::Git(stash::push_args("", true, false));
                let pop = Step::Git(words(&["stash", "pop"]));
                let mut only = vec![push.clone()];
                only.extend(list.iter().cloned());
                let mut migrate = only.clone();
                migrate.push(pop);
                Question {
                    title: "Checkout",
                    text: "Your local changes would be overwritten by checkout.".into(),
                    warning: None,
                    choices: vec![
                        ("Stash & Checkout", false, steps("Checkout", only)),
                        ("Migrate Changes", false, steps("Checkout", migrate)),
                    ],
                }
            }
            // (the hint names the setting)
            Job::Steps(title @ ("Pull" | "Sync"), list) if error.contains("pull.rebase") => {
                let rest: Vec<Step> = list.iter().skip(1).cloned().collect();
                let with = |flag: &str| {
                    let mut all = vec![Step::Git(words(&["pull", flag, "--no-edit"]))];
                    all.extend(rest.iter().cloned());
                    all
                };
                let rebase = {
                    let autostash = app.git.prefs.auto_stash;
                    let mut all = vec![Step::Pull {
                        rebase: true,
                        autostash,
                    }];
                    all.extend(rest.iter().cloned());
                    all
                };
                Question {
                    title,
                    text: "Your branch and the remote's each have commits the other does not have. How should they be put together?".into(),
                    warning: None,
                    choices: vec![
                        ("Merge", false, steps(title, with("--no-rebase"))),
                        ("Rebase", false, steps(title, rebase)),
                    ],
                }
            }
            Job::Steps("Push", _)
                if error.contains("fetch first") || error.contains("non-fast-forward") =>
            {
                Question {
                    title: "Push",
                    text: "Can't push refs to remote. Try running \"Pull\" first to integrate your changes.".into(),
                    warning: None,
                    choices: vec![(
                        "Pull",
                        false,
                        steps(
                            "Pull",
                            vec![Step::Pull {
                                rebase: false,
                                autostash: app.git.prefs.auto_stash,
                            }],
                        ),
                    )],
                }
            }
            _ => return,
        };
        app.git.ask_now(root, Dialog::Question(question));
    }

    /// A repository was cloned to `dir`.
    pub(in super::super) fn cloned(app: &mut App, ctx: &Context, dir: Option<PathBuf>) {
        let Some(dir) = dir else { return };
        app.notify(ctx, crate::said!("Cloned to {}", dir.display()));
        let question = Question {
            title: "Clone Repository",
            text: "Would you like to open the cloned repository?".into(),
            warning: None,
            choices: vec![
                (
                    "Open",
                    false,
                    Then::new(|app, _, dir, _| {
                        crate::file_finder::add_folder(app, dir.to_path_buf());
                    }),
                ),
                (
                    "Open in New Window",
                    false,
                    Then::new(|app, ctx, dir, _| {
                        crate::multiwindow::open_folder(app, ctx, dir);
                    }),
                ),
            ],
        };
        app.git.ask_now(&dir, Dialog::Question(question));
    }

    /// How often the remotes are fetched where that is on, in seconds.
    const EVERY: f64 = 180.0;

    pub(in super::super) fn auto_fetch(app: &mut App, ctx: &Context, now: f64) {
        if !app.git.prefs.auto_fetch {
            return;
        }
        let Some(root) = git::current_root(app) else {
            return;
        };
        let tracks = (app.git.repos.get(&root)).is_some_and(|s| s.upstream.is_some());
        if !tracks || app.git.busy > 0 {
            return;
        }
        let left = app
            .git
            .fetched
            .get(&root)
            .map_or(0.0, |at| at + EVERY - now);
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            return;
        }
        app.git.fetched.insert(root.clone(), now);
        let prune = app.git.prefs.prune_on_fetch;
        let key = format!("fetch:{}", root.display());
        app.git.spawn(ctx, key, move || {
            let args: &[&str] = if prune {
                &["fetch", "--prune"]
            } else {
                &["fetch"]
            };
            let _ = git::git(&root, args);
            Reply::Fetched(root)
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn every_command_is_in_the_palette_once() {
            let all: Vec<(String, i32)> = git::palette_entries().collect();
            for id in FIRST..=LAST {
                let n = all.iter().filter(|(_, i)| *i == id).count();
                assert_eq!(n, 1, "{id}");
            }
            assert_eq!(
                remote_branch("refs/remotes/origin/a/b"),
                Some(("origin", "a/b"))
            );
        }
    }
}
