//! Git Settings...: the settings of the Git Panel ([`Prefs`]), named as
//! VS Code's `git.*` and `scm.*` are described.

use super::dialogs::Answer;
use super::prefs::{After, NewFiles, Prefs, SortBy};
use egui::{RichText, Ui};

pub(super) fn ui(ui: &mut Ui, p: &mut Prefs, answer: &mut Option<Answer>) {
    let height = (ui.available_height() - 34.0).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("git_settings")
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| all(ui, p));
    ui.add_space(6.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.button("Close").clicked() {
            *answer = Some(Answer::Cancel);
        }
        if ui.button("Restore Defaults").clicked() {
            *p = Prefs::default();
        }
    });
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).strong());
}

fn choice<T: PartialEq + Copy>(ui: &mut Ui, label: &str, now: &mut T, all: &[(T, &'static str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        for (value, name) in all {
            ui.radio_value(now, *value, *name);
        }
    });
}

fn text(ui: &mut Ui, label: &str, hint: &str, value: &mut String) {
    let id = ui.label(label).id;
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    )
    .labelled_by(id);
}

fn all(ui: &mut Ui, p: &mut Prefs) {
    ui.set_width(ui.available_width());
    heading(ui, "Changes");
    ui.checkbox(
        &mut p.open_diff,
        "A click on a file opens its changes, not the file",
    );
    choice(
        ui,
        "Files git does not know yet:",
        &mut p.new_files,
        &[
            (NewFiles::Mixed, "With the changes"),
            (NewFiles::Separate, "In a group of their own"),
            (NewFiles::Hidden, "Hidden"),
        ],
    );
    choice(
        ui,
        "Sort the files by:",
        &mut p.sort,
        &[
            (SortBy::Name, "Name"),
            (SortBy::Path, "Path"),
            (SortBy::Status, "Status"),
        ],
    );
    ui.checkbox(&mut p.tree, "Show the files as a tree");
    ui.add_enabled(
        p.tree,
        egui::Checkbox::new(
            &mut p.compact_folders,
            "Put folders that hold only one folder on one line",
        ),
    );
    ui.checkbox(
        &mut p.always_staged,
        "Show Staged Changes also when there are none",
    );
    ui.checkbox(
        &mut p.discard_to_trash,
        "Discarding a new file moves it to the trash",
    );

    heading(ui, "Commit");
    ui.checkbox(
        &mut p.smart_commit,
        "Commit all changes when none are staged",
    );
    ui.add_enabled(
        !p.smart_commit,
        egui::Checkbox::new(
            &mut p.suggest_smart_commit,
            "Ask whether to do that when none are staged",
        ),
    );
    ui.checkbox(
        &mut p.smart_commit_new_files,
        "New files belong to all changes",
    );
    choice(
        ui,
        "After a commit:",
        &mut p.after_commit,
        &[
            (After::Nothing, "Nothing"),
            (After::Push, "Push"),
            (After::Sync, "Sync"),
        ],
    );
    ui.checkbox(
        &mut p.ask_unsaved,
        "Ask about unsaved files before a commit",
    );
    ui.checkbox(
        &mut p.validate_message,
        "Warn about long lines in the message (50 and 72 characters)",
    );
    ui.checkbox(&mut p.sign_off, "Sign off every commit (Signed-off-by)");
    ui.checkbox(
        &mut p.sign_commits,
        "Sign commits with GPG, X.509 or SSH, as git is set up to",
    );
    ui.checkbox(
        &mut p.confirm_empty_commits,
        "Ask before a commit without changes",
    );
    ui.checkbox(
        &mut p.allow_no_verify,
        "Allow commits that skip the hooks (No Verify)",
    );
    text(
        ui,
        "Ask before a commit to these branches:",
        "main, release/*",
        &mut p.protected_branches,
    );

    heading(ui, "Remote");
    ui.checkbox(&mut p.confirm_sync, "Ask before synchronizing");
    ui.checkbox(
        &mut p.rebase_when_sync,
        "Rebase instead of merging when synchronizing",
    );
    ui.checkbox(&mut p.follow_tags, "Push annotated tags when synchronizing");
    ui.checkbox(
        &mut p.auto_stash,
        "Put changes aside while pulling, and bring them back",
    );
    ui.checkbox(&mut p.auto_fetch, "Fetch every 3 minutes");
    ui.checkbox(
        &mut p.prune_on_fetch,
        "Forget deleted remote branches when fetching",
    );

    heading(ui, "Branches and stashes");
    text(
        ui,
        "The names of new branches begin with:",
        "",
        &mut p.branch_prefix,
    );
    ui.checkbox(
        &mut p.branches_by_name,
        "List branches by name, not by their last commit",
    );
    ui.checkbox(
        &mut p.message_for_stash,
        "Use the commit message for a stash",
    );
}
