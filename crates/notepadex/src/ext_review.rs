//! What an update of a Zed extension changes, shown before it is
//! installed, and the same for going back to the version before it
//! (nex_ext::receipts).

use crate::agent::{diff_lines, diff_ui, DiffLine};
use crate::app::App;
use egui::{RichText, Ui};
use nex_ext::{Changes, FileChange, FileKind, Pending};
use std::collections::HashMap;

/// The most lines of a file's changes that are shown.
const MAX_LINES: usize = 3000;
/// The most files that are listed: icon themes have more than a thousand.
const MAX_FILES: usize = 300;

enum Step {
    /// Install what was downloaded.
    Install(Box<Pending>),
    GoBack,
}

/// A question that waits for its answer.
pub struct Review {
    step: Step,
    changes: Changes,
    /// The changed lines of the files that were opened, by their place in
    /// `changes.files`, and whether some are left out.
    diffs: HashMap<usize, (Vec<DiffLine>, bool)>,
}

impl Review {
    /// None when there is nothing to ask.
    pub fn install(mut pending: Box<Pending>) -> Result<Review, Box<Pending>> {
        match pending.review.take() {
            Some(changes) => Ok(Review {
                step: Step::Install(pending),
                changes,
                diffs: HashMap::new(),
            }),
            None => Err(pending),
        }
    }

    pub fn back(changes: Changes) -> Review {
        Review {
            step: Step::GoBack,
            changes,
            diffs: HashMap::new(),
        }
    }

    pub fn id(&self) -> &str {
        &self.changes.id
    }

    pub fn discard(self, store: &nex_ext::Store) {
        if let Step::Install(pending) = &self.step {
            crate::extensions::discard(store, pending);
        }
    }
}

/// Text of an extension, without what could make it look like another:
/// line breaks and marks that turn the direction of writing.
pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' => '\n',
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                '\u{fffd}'
            }
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

pub(crate) fn one_line(text: &str, most: usize) -> String {
    let text = plain(text).replace('\n', " ");
    let mut out: String = text.chars().take(most).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

fn size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// "changed, 1.2 KB to 1.4 KB"
fn what_happens(f: &FileChange) -> String {
    let (a, b) = (size(f.sizes.0), size(f.sizes.1));
    match f.kind {
        FileKind::Added => format!("new, {b}"),
        FileKind::Removed => format!("removed, {a}"),
        FileKind::Changed if a == b => format!("changed, {b}"),
        FileKind::Changed => format!("changed, {a} to {b}"),
    }
}

fn lines((old, new): &(String, String)) -> (Vec<DiffLine>, bool) {
    // tabs and marks shown as what they are
    let clean = |t: &str| plain(&t.replace("\r\n", "\n").replace('\t', "    "));
    let mut lines = diff_lines(&clean(old), &clean(new), 2);
    let cut = lines.len() > MAX_LINES;
    lines.truncate(MAX_LINES);
    for l in &mut lines {
        let (DiffLine::Same(t) | DiffLine::Removed(t) | DiffLine::Added(t)) = l;
        if t.len() > 1000 {
            *t = one_line(t, 1000);
        }
    }
    (lines, cut)
}

/// Every frame: the first question.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(mut review) = app.extensions.next_review() else {
        return;
    };
    let name = one_line(&review.changes.name, 60);
    let (from, to) = (&review.changes.from, one_line(&review.changes.to, 40));
    let from = from.as_ref().map(|v| one_line(v, 40));
    let (title, button) = match (&review.step, &from) {
        (Step::GoBack, _) => (format!("Go back to {name} v{to}?"), "Go Back"),
        (_, Some(_)) => (format!("Update {name} to v{to}?"), "Update"),
        (_, None) => (format!("Install {name} v{to}?"), "Install Anyway"),
    };
    let mut open = true;
    let mut go = false;
    let mut cancel = false;
    let everything = allowed_everything(review.id());
    crate::os_window::simple(ctx, "extension-review", &title, 640.0, &mut open, |ui| {
        ui.label(match &from {
            Some(from) => format!("v{from} is installed. This is what v{to} changes:"),
            None => format!("Nothing is installed yet. This is what v{to} has:"),
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .id_salt("extension_review")
            .max_height(420.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let warn = ui.visuals().warn_fg_color;
                for w in &review.changes.warnings {
                    ui.colored_label(warn, format!("⚠ {}", one_line(w, 600)));
                }
                for n in &review.changes.notes {
                    ui.label(format!("• {}", one_line(n, 600)));
                }
                if everything {
                    ui.label("• You allowed it everything: the new version downloads, sends and runs what it wants without asking.");
                }
                ui.add_space(4.0);
                files(ui, &review.changes, &mut review.diffs);
            });
        ui.add_space(4.0);
        if let Some(sha) = &review.changes.archive {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("SHA-256 of the download:").small().weak());
                ui.label(RichText::new(sha).small().monospace());
            });
        }
        if let Some(link) = (review.changes.repository.as_deref())
            .filter(|r| r.starts_with("https://") || r.starts_with("http://"))
        {
            let shown = one_line(link, 100);
            ui.hyperlink_to(RichText::new(shown).small(), link);
        }
        if matches!(review.step, Step::Install(_)) && from.is_some() {
            ui.label(
                RichText::new("The installed version is kept, to go back to.")
                    .small()
                    .weak(),
            );
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            go = ui.button(button).clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if go {
        answer(app, ctx, review);
    } else if cancel || !open {
        review.discard(&app.extensions.store);
    } else {
        app.extensions.keep_review(review);
    }
}

fn files(ui: &mut Ui, changes: &Changes, diffs: &mut HashMap<usize, (Vec<DiffLine>, bool)>) {
    for (i, f) in changes.files.iter().enumerate().take(MAX_FILES) {
        let title = format!("{} ({})", one_line(&f.path, 120), what_happens(f));
        let Some(text) = &f.text else {
            // (as far in as the titles that open)
            ui.horizontal(|ui| {
                ui.add_space(ui.spacing().indent);
                ui.label(title);
            });
            continue;
        };
        egui::CollapsingHeader::new(title)
            .id_salt(("extension_review_file", i))
            .show(ui, |ui| {
                let (lines, cut) = diffs.entry(i).or_insert_with(|| lines(text));
                diff_ui(ui, ("extension_review_diff", i), lines, 220.0);
                if *cut {
                    ui.weak("There are more changes than fit here.");
                }
            });
    }
    if changes.files.len() > MAX_FILES {
        let more = changes.files.len() - MAX_FILES;
        ui.label(format!("... and {more} more files that change."));
    }
    if changes.same > 0 {
        ui.weak(match changes.same {
            1 => "1 file stays as it is.".to_string(),
            n => format!("{n} files stay as they are."),
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn allowed_everything(id: &str) -> bool {
    crate::ext_permissions::allows_everything(id)
}

#[cfg(target_arch = "wasm32")]
fn allowed_everything(_id: &str) -> bool {
    false
}

fn answer(app: &mut App, ctx: &egui::Context, review: Review) {
    let (id, name) = (review.changes.id.clone(), review.changes.name.clone());
    let to = review.changes.to.clone();
    let store = &mut app.extensions.store;
    let (done, said) = match review.step {
        Step::Install(pending) => (
            crate::extensions::apply(store, *pending),
            if review.changes.from.is_some() {
                format!("Updated {name} to v{to}.")
            } else {
                format!("Installed {name} v{to}.")
            },
        ),
        Step::GoBack => (
            crate::extensions::go_back(store, &id),
            format!("{name} is v{to} again."),
        ),
    };
    match done {
        Ok(()) => app.extensions.set_message(said, false),
        Err(e) => app
            .extensions
            .set_message(format!("{name} was not changed: {e}."), true),
    }
    crate::file_icons::clear(ctx);
    app.plugins_admin.extensions_changed();
    ctx.request_repaint();
}

/// The line with the previous version of an extension in the Zed Extensions
/// Manager. Returns whether to go back to it.
pub fn previous(ui: &mut Ui, ext: &nex_ext::Extension, store: &nex_ext::Store) -> bool {
    let mut back = false;
    if let Some(p) = store.previous.get(ext.id()).filter(|_| !ext.builtin) {
        ui.horizontal(|ui| {
            let version = one_line(&p.version, 40);
            ui.label(RichText::new(format!("Before: v{version}")).small());
            let b = ui.small_button("Go Back...");
            crate::a11y::rename(&b, &format!("Go back to {} v{version}", ext.manifest.name));
            back = b.clicked();
        });
    }
    back
}

/// The details of an installed extension, as text.
pub fn details(store: &nex_ext::Store, id: &str) -> Vec<(String, bool)> {
    use nex_ext::Source;
    let Some(receipt) = store.receipt(id) else {
        let said = "There is no record of this install: it is from before NotepadEX kept them. The next update makes one.";
        return vec![(said.into(), false)];
    };
    let mut out = Vec::new();
    let mut from = String::from(match receipt.source {
        Source::Registry => "Installed from Zed's registry",
        Source::Folder => "Installed from a folder",
        Source::Unknown => "Installed",
    });
    if let Some(secs) = receipt.installed {
        let date = crate::edit_ops::format_date_time("yyyy-MM-dd HH:mm", secs as i64);
        from += &format!(" on {date} (UTC)");
    }
    out.push((from, false));
    if let Some(sha) = &receipt.archive {
        out.push((format!("SHA-256 of the download: {sha}"), false));
    }
    out.push(match store.check_files(id) {
        Some(Ok(c)) if c.changed.is_empty() => {
            (format!("{} files, none changed since", c.files), false)
        }
        Some(Ok(c)) => (
            format!("Changed since: {}", one_line(&c.changed.join(", "), 400)),
            true,
        ),
        Some(Err(e)) => (e, true),
        None => return out,
    });
    out
}

/// Shows [`details`].
pub fn show_details(ui: &mut Ui, lines: &[(String, bool)]) {
    for (text, warn) in lines {
        let text = RichText::new(text).small();
        let text = match warn {
            true => text.color(ui.visuals().warn_fg_color),
            false => text.weak(),
        };
        ui.add(egui::Label::new(text).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_shows_what_is_there() {
        let (l, cut) = lines(&("a\r\nb\n".into(), "a\n\tb\u{202e}\n".into()));
        assert!(!cut);
        assert_eq!(
            l,
            [
                DiffLine::Same("a".into()),
                DiffLine::Removed("b".into()),
                DiffLine::Added("    b\u{fffd}".into()),
            ]
        );
        let many: String = (0..5000).map(|i| format!("{i}\n")).collect();
        let (l, cut) = lines(&(String::new(), many));
        assert!(cut && l.len() == MAX_LINES);
    }

    #[test]
    fn sizes() {
        assert_eq!(size(12), "12 bytes");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(3 << 20), "3.0 MB");
    }
}
